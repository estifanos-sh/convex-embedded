//! docs/spec/runtime/kernel.yaml, Opened; docs/spec/runtime/handlers.yaml, Owned, Action

#![expect(
    clippy::cast_possible_truncation,
    clippy::cast_sign_loss,
    clippy::cast_precision_loss,
    reason = "a Convex number is an f64: counts, sizes and times cross to it and back at the port"
)]

mod carry;
pub(crate) mod convert;
pub(crate) mod cursor;
pub(crate) mod ids;
mod keys;
pub(crate) mod meter;

pub(crate) use meter::{Appended, Proves, Walked};
pub(crate) use tracker::Base;

/// docs/spec/runtime/kernel.yaml, Gauged
#[cfg(feature = "counters")]
pub(crate) fn meter_predicted() -> Result<crate::Predicted, storage::StorageError> {
    meter::Meter::predicted()
}

/// docs/spec/runtime/kernel.yaml, Gauged
#[cfg(feature = "counters")]
pub(crate) fn meter_nested(
    calls: usize,
    size: usize,
    context: usize,
) -> Result<u64, storage::StorageError> {
    meter::Meter::nesting(calls, size, context)
}

/// docs/spec/runtime/kernel.yaml, Gauged
#[cfg(feature = "counters")]
pub(crate) fn meter_thrown() -> Result<[u64; 2], storage::StorageError> {
    meter::Meter::thrown()
}

mod nest;
mod open;
mod query;
pub(crate) mod registry;
mod revision;
pub(crate) mod rows;
mod session;
mod sleepers;
mod state;
pub(crate) mod tracker;
mod vector;

use std::collections::{BTreeMap, VecDeque};

use binding::{Failure, RemoteOptions, WatchChange, WatchedDoc};
use runtime::{Kind, Now, Run, RunId};
use rustc_hash::FxHashMap;
use storage::{
    EmbeddedStore, JobCompletion, MutationStatus, RowChangeOp, RunEffects, RunFinish, RunPush,
    RunRoom, RunStart, RunWrite, ScheduledFunctionKind, StorageError,
};
use value::{Entropy, Hex, Large, Limits, Object, Time, Value, Wall};

use crate::calls::CallId;
use crate::files::Urls;

use self::ids::Ids;
pub(crate) use self::query::{stood, stored_key};
use self::registry::{Declared, Function, Placement, Registry, canonical};
pub(crate) use self::registry::{SealedArg, Veil};
use self::session::{Env, Fault, Requested, Session, authored, fault, thrown_name};
pub(crate) use self::session::{device_url, gone};
use self::sleepers::Sleepers;
use self::state::{Finished, Grant, Replay, State};
pub(crate) use self::tracker::{Paged, ReadSet};

pub(crate) use self::state::{End, Ends, Pins, Split};

/// docs/spec/runtime/kernel.yaml, Validated
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn missing(name: &str) -> Fault {
    fault(
        "EMBEDDED_INVALID_ARGUMENT",
        &value::Reach::absent(canonical(name)),
    )
}

/// docs/spec/runtime/dispatch.yaml, Nested
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn wanted(name: &str, held: Kind, wanted: Kind) -> Fault {
    let word = |kind| match kind {
        Kind::Query => "Query",
        Kind::Mutation => "Mutation",
        Kind::Action => "Action",
    };
    session::invalid(&format!(
        "Trying to execute {} as {}, but it is defined as {}.",
        registry::path(name).concat(),
        word(wanted),
        word(held)
    ))
}

/// docs/spec/runtime/kernel.yaml, Pushed
pub(crate) struct Push {
    pub(crate) function: String,
    pub(crate) schema_hash: String,
    pub(crate) module_graph_hash: String,
}

/// docs/spec/runtime/kernel.yaml, Pushed; docs/spec/storage/outbox.md, Parked
pub(crate) enum Pushed {
    Minted(String),
    Parked(String),
}

impl Pushed {
    pub(crate) fn id(&self) -> &str {
        match self {
            Self::Minted(id) | Self::Parked(id) => id,
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Validated
#[derive(Default)]
pub(crate) struct Options {
    /// docs/spec/runtime/kernel.yaml, Validated
    pub(crate) internal: bool,
    pub(crate) replay: Option<storage::RunCall>,
    /// docs/spec/runtime/kernel.yaml, Pushed
    pub(crate) push: Option<(Pushed, Push)>,
    /// docs/spec/runtime/kernel.yaml, Leased
    pub(crate) job: Option<String>,
    pub(crate) pins: Pins,
    /// docs/spec/runtime/kernel.yaml, Admitted
    pub(crate) token: Option<String>,
    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) partition: String,
    pub(crate) identity: Option<Value>,
    /// docs/spec/runtime/kernel.yaml, Acked; docs/spec/fields/base.yaml, Device
    pub(crate) handed: storage::Handed,
    /// docs/spec/fields/sealed.yaml, Laid
    pub(crate) laid: bool,
    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) base: Option<Base>,
}

pub(crate) struct Call<'a> {
    pub(crate) name: &'a str,
    pub(crate) kind: Kind,
    pub(crate) args: &'a [u8],
    pub(crate) options: Options,
}

/// docs/spec/runtime/kernel.yaml, Owned
pub(crate) struct Context<'a, S = storage::Step<'a>> {
    pub(crate) store: &'a S,
    pub(crate) urls: &'a mut Urls,
    pub(crate) now: Time,
    /// docs/spec/runtime/kernel.yaml, Gated
    pub(crate) standing: &'a str,
    /// docs/spec/fields/sealed.yaml, Call
    pub(crate) sealer: &'a mut crate::sealer::Sealer,
    pub(crate) sealing: &'a mut seal::Entropy,
    /// docs/spec/sync/peers.yaml, Effects
    pub(crate) rooms: &'a mut crate::rooms::Rooms,
    /// docs/spec/mutations/online.yaml, Woken
    pub(crate) pages: Option<&'a crate::client::Client>,
}

impl<S> Context<'_, S> {
    /// docs/spec/storage/lifecycle.yaml, Stepped
    fn lend<'b>(&'b mut self, step: &'b storage::Step<'b>) -> Context<'b> {
        Context {
            store: step,
            urls: self.urls,
            now: self.now,
            standing: self.standing,
            sealer: self.sealer,
            sealing: self.sealing,
            rooms: self.rooms,
            pages: self.pages,
        }
    }
}

impl Context<'_, EmbeddedStore> {
    /// docs/spec/storage/lifecycle.yaml, Stepped; docs/spec/runtime/kernel.yaml, Broken
    fn step<T>(
        &mut self,
        work: impl FnOnce(&mut Context<'_>) -> Result<T, Fault>,
    ) -> Result<T, Fault> {
        let store = self.store;
        crate::broken::stepped(store, |step| Ok(work(&mut self.lend(step)))).map_err(authored)?
    }
}

/// docs/spec/runtime/kernel.yaml, Recorded
#[derive(Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is an independent fact one run reports, not a state"
)]
pub(crate) struct Reads {
    pub(crate) set: ReadSet,
    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) walked: meter::Walked,
    /// docs/spec/queries/watches.yaml, Rebuilt
    pub(crate) proved: meter::Walked,
    pub(crate) pages: Vec<Paged>,
    pub(crate) waiting: bool,
    /// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/fields/disclosure.yaml, Manifest
    pub(crate) unreached: bool,
    /// docs/spec/queries/watches.yaml, Unreturned
    pub(crate) unreturned: bool,
    /// docs/spec/queries/watches.yaml, Unreturned
    pub(crate) unmatched: bool,
    /// docs/spec/files/reads.yaml, Uninstalled
    pub(crate) unfiled: bool,
    /// docs/spec/fields/sealed.yaml, Served
    pub(crate) refusals: Vec<Failure>,
    pub(crate) foreign: bool,
    pub(crate) misses: Vec<String>,
}

impl Reads {
    pub(crate) fn empty() -> Self {
        Self {
            set: ReadSet::empty(),
            walked: meter::Walked::default(),
            proved: meter::Walked::default(),
            pages: Vec::new(),
            waiting: false,
            unreached: false,
            unreturned: false,
            unmatched: false,
            unfiled: false,
            refusals: Vec::new(),
            foreign: false,
            misses: Vec::new(),
        }
    }

    /// docs/spec/fields/sealed.yaml, Served
    pub(crate) fn escaped(&self, thrown: &Failure) -> bool {
        self.refusals.iter().any(|met| {
            met.code == thrown.code
                && met.refusal == thrown.refusal
                && met.message == thrown.message
                && session::thrown_name(met) == thrown.name.as_deref()
        })
    }

    /// docs/spec/queries/pagination.yaml, Unpinned
    pub(crate) fn unpinned(&self) -> bool {
        self.pages.iter().any(|read| !read.pinned)
    }
}

/// docs/spec/runtime/kernel.yaml, Recorded
pub(crate) enum Done {
    Returned(Vec<u8>),
    /// docs/spec/runtime/kernel.yaml, Recorded
    Threw(Fault),
    /// docs/spec/runtime/kernel.yaml, Recorded
    Failed(Fault),
    /// docs/spec/runtime/tabs.yaml, Receipt; docs/spec/runtime/kernel.yaml, Decided
    Kept(Fault),
    /// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/storage/end.md, Failed
    Unread(StorageError),
    /// docs/spec/storage/end.md, Sync
    Unsettled(Vec<u8>, Option<String>),
    /// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/storage/close.md, Ended
    Refused(crate::broken::Refusal),
}

pub(crate) struct Ran {
    pub(crate) done: Done,
    pub(crate) reads: Option<Reads>,
    pub(crate) commit: Option<Commit>,
    /// docs/spec/runtime/kernel.yaml, Validated
    pub(crate) value: Option<Value>,
    /// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/fields/disclosure.yaml, Unlanded; docs/spec/fields/sealed.yaml, Unkeyed; docs/spec/mutations/online.yaml, Unheld
    pub(crate) unready: Option<Unready>,
    /// docs/spec/runtime/kernel.yaml, Decided
    pub(crate) members: bool,
    /// docs/spec/mutations/online.yaml, Crossed
    pub(crate) unvouched: bool,
    /// docs/spec/fields/sealed.yaml, Quoted
    pub(crate) opened: bool,
}

/// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/fields/disclosure.yaml, Unlanded; docs/spec/fields/sealed.yaml, Unkeyed
pub(crate) enum Unready {
    Unlanded,
    /// docs/spec/mutations/online.yaml, Unheld
    Unheld,
    /// docs/spec/mutations/online.yaml, Unheld; docs/spec/fields/sealed.yaml, Looked
    Unmapped(std::collections::BTreeSet<(String, String)>),
    /// docs/spec/mutations/online.yaml, Woken
    Dormant(Vec<String>),
    /// docs/spec/sync/keys.yaml, Invited
    Shared,
}

/// docs/spec/runtime/kernel.yaml, Recorded
struct Refused {
    fault: Fault,
    /// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/fields/sealed.yaml, Unkeyed
    unready: Option<Unready>,
}

impl From<Fault> for Refused {
    fn from(fault: Fault) -> Self {
        Self {
            fault,
            unready: None,
        }
    }
}

impl From<crate::sealer::Unsealed> for Refused {
    fn from(unsealed: crate::sealer::Unsealed) -> Self {
        Self {
            fault: unsealed.failure,
            unready: unsealed.unready,
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Recorded
pub(crate) struct Commit {
    pub(crate) change: WatchChange,
    pub(crate) scheduled: bool,
    pub(crate) pushed: Option<String>,
    /// docs/spec/runtime/kernel.yaml, Recorded
    pub(crate) removed: Vec<(String, Value)>,
    /// docs/spec/runtime/kernel.yaml, Recorded
    pub(crate) moved: Vec<(String, String, Value)>,
    /// docs/spec/sync/peers.yaml, Committed, Ranked
    pub(crate) rendered: remote::link::room::Moved,
}

impl Commit {
    /// docs/spec/runtime/kernel.yaml, Recorded
    fn effect(change: WatchChange, scheduled: bool) -> Self {
        Self {
            change,
            scheduled,
            pushed: None,
            removed: Vec::new(),
            moved: Vec::new(),
            rendered: remote::link::room::Moved::default(),
        }
    }
}

impl Ran {
    /// docs/spec/mutations/online.yaml, Unheld
    pub(crate) const fn unheld(&self) -> bool {
        matches!(self.unready, Some(Unready::Unheld | Unready::Unmapped(_)))
    }

    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn exceeded(&mut self) {
        self.done = Done::Threw(exceeded(UNREAD));
        self.unready = None;
    }

    fn threw(failure: Fault, members: bool) -> Self {
        Self {
            members,
            ..Self::done(Done::Threw(failure))
        }
    }

    /// docs/spec/mutations/online.yaml, Crossed
    pub(crate) fn crossed(&mut self) {
        if self.unvouched && matches!(self.done, Done::Threw(_)) {
            self.done = Done::Threw(authored(StorageError::Unheld(
                "what this call read, made before its store was emptied,".to_owned(),
            )));
        }
    }

    const fn done(done: Done) -> Self {
        Self {
            done,
            reads: None,
            commit: None,
            value: None,
            unready: None,
            members: false,
            unvouched: false,
            opened: false,
        }
    }

    fn failed(failure: Fault) -> Self {
        Self::done(Done::Failed(failure))
    }

    /// docs/spec/runtime/kernel.yaml, Opened
    pub(crate) fn unready() -> Self {
        Self::failed(fault(
            "EMBEDDED_INVARIANT",
            "the application's pack is not installed",
        ))
    }
}

/// docs/spec/runtime/kernel.yaml, Awaited
pub(crate) struct Wait {
    pub(crate) run: u64,
    pub(crate) effect: u64,
    pub(crate) request: Value,
}

/// docs/spec/runtime/kernel.yaml, Awaited, Loaded; docs/spec/storage/outbox.md, Parked
pub(crate) struct Parked {
    run: u64,
    request: Requested,
    pub(crate) loading: Unready,
    failure: Fault,
    pub(crate) mutation: String,
    pub(crate) name: String,
    pub(crate) args: Vec<u8>,
}

impl Parked {
    /// docs/spec/runtime/kernel.yaml, Awaited, Reopened
    pub(crate) fn ended(self, failure: Failure) -> Self {
        Self {
            failure: Box::new(failure),
            ..self
        }
    }

    /// docs/spec/storage/outbox.md, Parked
    pub(crate) fn refused(&self) -> binding::CoreAnswer {
        binding::CoreAnswer::Threw {
            failure: (*self.failure).clone(),
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Loaded
pub(crate) enum Rerun {
    Parked(Parked),
    Answered(binding::CoreAnswer),
    Ended,
}

/// docs/spec/fields/sealed.yaml, Looked
pub(crate) fn crossed(error: &remote::RemoteError) -> bool {
    meter::Metric::named(&error.to_string()).is_some()
}

/// docs/spec/fields/sealed.yaml, Looked
const UNREAD: &str = "a lookup of a hosted id this call names crossed a read limit";

impl Parked {
    /// docs/spec/fields/sealed.yaml, Looked
    pub(crate) fn exceeded(self) -> Self {
        Self {
            failure: exceeded(UNREAD),
            ..self
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Dispatched
#[derive(Clone, Copy, PartialEq, Eq)]
pub(crate) enum Runner {
    Call(CallId),
    Job,
    Watch,
}

impl Runner {
    pub(crate) const fn call(self) -> Option<CallId> {
        match self {
            Self::Call(call) => Some(call),
            Self::Job | Self::Watch => None,
        }
    }
}

pub(crate) struct Settled {
    pub(crate) runner: Runner,
    pub(crate) ran: Ran,
}

#[derive(Default)]
pub(crate) struct Advanced {
    pub(crate) settled: Vec<Settled>,
    pub(crate) waits: Vec<Wait>,
    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) parked: Vec<Parked>,
    /// docs/spec/runtime/kernel.yaml, Awaited
    pub(crate) commits: Vec<Commit>,
}

/// docs/spec/runtime/kernel.yaml, Awaited
struct Active {
    runner: Runner,
    state: State,
}

/// docs/spec/runtime/kernel.yaml, Opened; docs/spec/runtime/handlers.yaml, Touched
enum Script {
    /// docs/spec/runtime/kernel.yaml, Opened
    Placed {
        root: Root,
        seed: [u8; 16],
    },
    Open(runtime::Engine),
    /// docs/spec/runtime/kernel.yaml, Opened
    Refused(Failure),
}

impl Script {
    /// docs/spec/runtime/kernel.yaml, Opened
    fn open(&mut self, now: Now) -> Result<&mut runtime::Engine, Fault> {
        if let Self::Placed { root, seed } = self {
            #[cfg(feature = "counters")]
            let _phase = storage::Phase::enter("engine open");
            let opened = installed(root)
                .map_err(|error| definition(&error.to_string()))
                .and_then(|pack| {
                    runtime::Engine::open(pack, now, *seed)
                        .map_err(|error| definition(&error.to_string()))
                });
            *self = match opened {
                Ok(engine) => Self::Open(engine),
                Err(failure) => Self::Refused(failure),
            };
        }
        match self {
            Self::Open(engine) => Ok(engine),
            Self::Refused(failure) => Err(Box::new(failure.clone())),
            Self::Placed { .. } => Err(fault(
                "EMBEDDED_INVARIANT",
                "the application's engine did not open",
            )),
        }
    }

    const fn engine(&self) -> Option<&runtime::Engine> {
        match self {
            Self::Open(engine) => Some(engine),
            Self::Placed { .. } | Self::Refused(_) => None,
        }
    }
}

pub(crate) struct Handlers {
    script: Script,
    registry: Registry,
    ids: Ids,
    entropy: Entropy,
    next: u64,
    runs: FxHashMap<u64, Active>,
    schema_hash: String,
    module_graph_hash: String,
    /// docs/spec/runtime/kernel.yaml, Awaited
    sleeping: Sleepers,
    /// docs/spec/runtime/kernel.yaml, Opened
    names: value::Names,
}

/// docs/spec/runtime/kernel.yaml, Rooted; docs/spec/runtime/pack/signature.yaml, Unsigned
#[derive(Clone)]
pub(crate) struct Root {
    pub(crate) manifest: String,
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "a browser's worker places ICU's section in OPFS")
    )]
    pub(crate) icu: Option<String>,
    pub(crate) key: Option<pack::Key>,
    /// docs/spec/runtime/kernel.yaml, Rooted
    pub(crate) cache: Option<String>,
}

impl Root {
    /// docs/spec/runtime/kernel.yaml, Rooted
    pub(crate) fn new(
        manifest: String,
        icu: Option<String>,
        key: Option<&str>,
        cache: Option<String>,
    ) -> Result<Self, Failure> {
        let key = match key {
            Some(hex) => Some(pack::Key::decode(hex).ok_or_else(unkeyed)?),
            None => None,
        };
        Ok(Self {
            manifest,
            icu,
            key,
            cache,
        })
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unkeyed() -> Failure {
    definition("the application's pack key is not an Ed25519 public key in hexadecimal")
}

/// docs/spec/runtime/kernel.yaml, Rooted
fn installed(root: &Root) -> Result<pack::Installed, pack::Error> {
    let opened = opened(root)?;
    if let Some(key) = &root.key {
        opened.manifest().verify(key)?;
    }
    Ok(opened)
}

fn opened(root: &Root) -> Result<pack::Installed, pack::Error> {
    #[cfg(unix)]
    let (place, root) = {
        let (folder, file) = pack::Folder::of(&root.manifest)?;
        let folder = match &root.icu {
            Some(icu) => {
                let section = pack::Section::new("icu", runtime::ICU, 0)
                    .ok_or_else(|| pack::Error::Malformed("icu".to_owned()))?;
                folder.with(section.file(), icu)
            }
            None => folder,
        };
        (std::rc::Rc::new(folder), file)
    };
    #[cfg(target_arch = "wasm32")]
    let (place, root) = (
        std::rc::Rc::new(storage::opfs::Folder),
        root.manifest.clone(),
    );
    pack::Installed::open(place, &root, &runtime::ENGINE)
}

/// docs/spec/runtime/kernel.yaml, Rooted
#[cfg(unix)]
pub struct Placed {
    pub root: String,
    pub graph: String,
    pub schema: String,
    pub store: Vec<u8>,
}

/// docs/spec/runtime/kernel.yaml, Rooted
#[cfg(unix)]
pub fn place(origin: &dyn pack::Origin, dir: &str) -> Result<Placed, Failure> {
    let install = pack::Install::open(dir).map_err(|error| refused(&error))?;
    install
        .place(origin, &runtime::ENGINE)
        .map_err(|error| refused(&error))?;
    mapped(&install.root().to_string_lossy())
}

/// docs/spec/runtime/kernel.yaml, Rooted; docs/spec/runtime/pack/place.yaml, Placed
#[cfg(unix)]
pub fn mapped(root: &str) -> Result<Placed, Failure> {
    let bundled = Root {
        manifest: root.to_owned(),
        icu: None,
        key: None,
        cache: None,
    };
    let mut pack = opened(&bundled).map_err(|error| refused(&error))?;
    let (graph, schema) = (pack.manifest().graph.hex(), pack.manifest().schema.hex());
    let store = pack::Name::decode(STORE_SCHEMA)
        .ok_or_else(|| pack::Error::Malformed(STORE_SCHEMA.to_owned()))
        .and_then(|name| pack::Pack::read(&mut pack, &name))
        .map_err(|error| refused(&error))?
        .to_vec();
    Ok(Placed {
        root: bundled.manifest,
        graph,
        schema,
        store,
    })
}

/// docs/spec/runtime/kernel.yaml, Rooted
const STORE_SCHEMA: &str = "app/schema";

/// docs/spec/runtime/kernel.yaml, Installed; docs/spec/runtime/handlers.yaml, Touched
pub(crate) fn trial(
    root: &Root,
    now: Time,
    opened: Option<&[u8]>,
) -> Result<Option<String>, Failure> {
    let pack = installed(root).map_err(|error| definition(&error.to_string()))?;
    let digest = pack.manifest().digest().hex();
    if opened == Some(digest.as_bytes()) {
        return Ok(None);
    }
    #[cfg(feature = "counters")]
    let _phase = storage::Phase::enter("engine trial");
    let now = Now::from(now);
    runtime::Engine::open(pack, now, [0; 16]).map_err(|error| definition(&error.to_string()))?;
    Ok(Some(digest))
}

/// docs/spec/runtime/kernel.yaml, Rooted; docs/spec/fields/sealed.yaml, Call
pub(crate) fn pack_schema(root: &Root) -> Result<Option<binding::Schema>, Failure> {
    let name = pack::Name::decode(STORE_SCHEMA)
        .ok_or_else(|| definition(&pack::Error::Malformed(STORE_SCHEMA.to_owned()).to_string()))?;
    let mut pack = installed(root).map_err(|error| definition(&error.to_string()))?;
    let bytes =
        pack::Pack::read(&mut pack, &name).map_err(|error| definition(&error.to_string()))?;
    if bytes.is_empty() {
        return Ok(None);
    }
    let mut reader = value::Reader::new(&bytes);
    let schema = binding::Schema::decode(&mut reader).map_err(Failure::from)?;
    reader.finish().map_err(Failure::from)?;
    Ok(Some(schema))
}

#[cfg(unix)]
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn refused(error: &pack::Error) -> Failure {
    Failure::coded(error.code(), error.to_string())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn definition(message: &str) -> Failure {
    Failure::coded("EMBEDDED_DEFINITION", message)
}

/// docs/spec/runtime/handlers.yaml, Skew
fn skewed(schema: &str, graph: &str, options: &RemoteOptions) -> Result<(), Failure> {
    if schema == options.schema_hash && graph == options.module_graph_hash {
        return Ok(());
    }
    Err(definition(
        "the pack installed is not the build the replication options name",
    ))
}

/// docs/spec/runtime/kernel.yaml, Pushed
fn seed_of(seed: &str) -> [u8; 16] {
    let mut state: u32 = 2_166_136_261;
    for unit in seed.encode_utf16() {
        state = (state ^ u32::from(unit)).wrapping_mul(16_777_619);
    }
    let mut out = [0u8; 16];
    out[..4].copy_from_slice(&state.to_le_bytes());
    out
}

/// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/runtime/limits/transactions.yaml, Replay
#[inline(never)]
fn replays(
    store: &storage::Step<'_>,
    state: &mut State,
    args: &Value,
    contexts: [usize; 5],
) -> Result<(), storage::StorageError> {
    if state.replay.is_none() {
        return Ok(());
    }
    let held = meter::Held {
        epoch: matches!(store.deployment().epoch()?, Some(storage::Epoch::Named(_))),
        answered: store.run().acked()?.is_some(),
    };
    state.meter.replays(args, held, contexts)
}

pub(crate) fn record(failure: &Failure) -> String {
    let mut out = String::new();
    out.push('{');
    if let Some(code) = &failure.code {
        out.push_str("\"code\":");
        storage::json::write_text(code, &mut out);
        out.push(',');
    }
    if let Some(data) = &failure.data {
        out.push_str("\"data\":");
        storage::json::write(data, &mut out);
        out.push(',');
        if failure.code.is_none() {
            out.push_str("\"kind\":\"convex\"}");
            return out;
        }
    }
    out.push_str("\"kind\":\"error\",\"message\":");
    storage::json::write_text(&failure.message, &mut out);
    out.push_str(",\"name\":");
    let name = match (&failure.name, &failure.code) {
        (Some(name), _) => name,
        (None, Some(_)) => "ConvexEmbeddedError",
        (None, None) => "Error",
    };
    storage::json::write_text(name, &mut out);
    if let Some(refusal) = &failure.refusal {
        out.push_str(",\"refusal\":");
        storage::json::write_text(refusal, &mut out);
    }
    out.push('}');
    out
}

/// docs/spec/fields/sealed.yaml, Looked
fn parked(rows: Vec<(String, String)>, fault: Fault) -> Refused {
    Refused {
        fault,
        unready: Some(Unready::Unmapped(rows.into_iter().collect())),
    }
}

fn exceeded(message: &str) -> Fault {
    authored(StorageError::Exceeded(message.to_owned()))
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unread() -> Fault {
    fault(
        "EMBEDDED_INVARIANT",
        "the handler returned bytes that are not a value",
    )
}

/// docs/spec/runtime/kernel.yaml, Bounded
fn bounded(name: &str, returned: &[u8]) -> Result<(), Fault> {
    if let Some(crossed) = Value::crossed(returned).map_err(|_| unread())? {
        return Err(unbounded(name, &format!("invalid: {crossed}")));
    }
    let size = Value::measure(returned).map_err(|_| unread())?;
    if size > Limits::FUNCTION_RESULT_BYTES {
        return Err(unbounded(
            name,
            &format!(
                "is too large (actual: {}, limit: {})",
                Large::format(size),
                Large::format(Limits::FUNCTION_RESULT_BYTES)
            ),
        ));
    }
    Ok(())
}

/// docs/spec/runtime/kernel.yaml, Bounded
#[cold]
#[optimize(size)]
#[inline(never)]
fn unbounded(name: &str, crossed: &str) -> Fault {
    exceeded(&unbounded_text(name, crossed))
}

/// docs/spec/runtime/kernel.yaml, Bounded
#[cold]
#[optimize(size)]
#[inline(never)]
fn unbounded_text(name: &str, crossed: &str) -> String {
    format!(
        "Function {} return value {crossed}",
        registry::path(name).concat()
    )
}

fn reads_of(state: &mut State, unreached: bool) -> Reads {
    let mut tracker = std::mem::take(&mut state.tracker);
    let (waiting, foreign) = (tracker.waiting, tracker.foreign);
    let (unreturned, unmatched) = (tracker.unreturned, tracker.unmatched);
    let unfiled = tracker.unfiled;
    let refusals = std::mem::take(&mut tracker.refusals);
    let (set, pages, misses) = tracker.wire();
    let (walked, proved) = state.meter.walked();
    Reads {
        set,
        walked,
        proved,
        pages,
        waiting,
        unreached,
        unreturned,
        unmatched,
        unfiled,
        refusals,
        foreign,
        misses,
    }
}

fn pending(value: &Value) -> bool {
    let mut stack = vec![value];
    while let Some(next) = stack.pop() {
        match next {
            Value::CommitTs => return true,
            Value::Array(items) => stack.extend(items),
            Value::Object(fields) => stack.extend(fields.values()),
            _ => {}
        }
    }
    false
}

/// docs/spec/runtime/value.yaml, Names
fn reserved(value: &Value) -> Option<&str> {
    match value {
        Value::Object(object) => object.iter().find_map(|(name, value)| {
            if name.starts_with('$') {
                Some(name)
            } else {
                reserved(value)
            }
        }),
        Value::Array(items) => items.iter().find_map(reserved),
        _ => None,
    }
}

impl Handlers {
    /// docs/spec/runtime/kernel.yaml, Opened
    pub(crate) fn open(
        root: &Root,
        entropy: &mut Entropy,
        options: Option<&RemoteOptions>,
    ) -> Result<Self, Failure> {
        #[cfg(feature = "counters")]
        let _phase = storage::Phase::enter("install registry");
        let mut pack = installed(root).map_err(|error| definition(&error.to_string()))?;
        let registry = runtime::functions(&mut pack)
            .map_err(|error| definition(&error.to_string()))
            .and_then(|described| Registry::decode(&described).map_err(Failure::from))?;
        let manifest = pack.manifest();
        let (schema_hash, module_graph_hash) = (manifest.schema.hex(), manifest.graph.hex());
        if let Some(options) = options {
            skewed(&schema_hash, &module_graph_hash, options)?;
        }
        runtime::Engine::verify(&mut pack).map_err(|error| definition(&error.to_string()))?;
        let draw = entropy.read();
        let mut seed = [0u8; 16];
        seed.copy_from_slice(&draw[..16]);
        let ids = Ids::default();
        let own = Entropy::new(entropy.read());
        Ok(Self {
            script: Script::Placed {
                root: root.clone(),
                seed,
            },
            registry,
            ids,
            entropy: own,
            next: 0,
            runs: FxHashMap::default(),
            schema_hash,
            module_graph_hash,
            sleeping: Sleepers::default(),
            names: value::Names::default(),
        })
    }

    /// docs/spec/runtime/kernel.yaml, Pushed
    pub(crate) fn hashes(&self) -> (&str, &str) {
        (&self.schema_hash, &self.module_graph_hash)
    }

    /// docs/spec/runtime/handlers.yaml, Skew
    pub(crate) fn skew(&self, options: &RemoteOptions) -> Result<(), Failure> {
        skewed(&self.schema_hash, &self.module_graph_hash, options)
    }

    /// docs/spec/runtime/kernel.yaml, Pushed
    pub(crate) fn push(&mut self, name: &str) -> Option<(String, Push)> {
        let function = self.registry.get(canonical(name))?;
        if function.kind != Kind::Mutation || function.placement != Placement::Replicated {
            return None;
        }
        Some((
            Hex::encode(&self.entropy.read()[..16]),
            Push {
                function: name.to_owned(),
                schema_hash: self.schema_hash.clone(),
                module_graph_hash: self.module_graph_hash.clone(),
            },
        ))
    }

    pub(crate) const fn registry(&self) -> &Registry {
        &self.registry
    }

    pub(crate) fn functions(&self) -> Value {
        self.registry.placed()
    }

    /// docs/spec/runtime/kernel.yaml, Pushed
    pub(crate) fn hosted(&self, name: &str) -> bool {
        self.registry.hosted(canonical(name)).is_some()
    }

    /// docs/spec/sync/hosted.yaml, Unnamed
    pub(crate) fn absent(&self, name: &str) -> bool {
        let name = canonical(name);
        self.registry.get(name).is_none() && self.registry.hosted(name).is_none()
    }

    /// docs/spec/runtime/kernel.yaml, Pushed
    pub(crate) fn replicated(&self, name: &str) -> bool {
        self.registry.get(canonical(name)).is_some_and(|function| {
            function.kind == Kind::Mutation && function.placement == Placement::Replicated
        })
    }

    /// docs/spec/runtime/kernel.yaml, Validated; docs/spec/fields/sealed.yaml, Unkeyed
    pub(crate) fn seals(&self, name: &str, args: &[u8]) -> bool {
        let Some(declared) = self
            .registry
            .get(canonical(name))
            .and_then(|function| self.registry.declared(function).ok())
        else {
            return false;
        };
        if declared.sealed.is_empty() {
            return false;
        }
        let Ok(Value::Object(object)) = Value::decode(args) else {
            return true;
        };
        declared
            .sealed
            .iter()
            .any(|arg| object.get(&arg.name).is_some())
    }

    /// docs/spec/fields/sealed.yaml, Quoted
    pub(crate) fn declares(&self, name: &str) -> bool {
        self.registry
            .get(canonical(name))
            .and_then(|function| self.registry.declared(function).ok())
            .is_none_or(|declared| !declared.sealed.is_empty())
    }

    /// docs/spec/mutations/online.yaml, Barrier; docs/spec/fields/sealed.yaml, Unkeyed
    pub(crate) fn keyless(
        &self,
        (step, sealer): (&storage::Step<'_>, &mut crate::sealer::Sealer),
        name: &str,
        args: &Value,
    ) -> Result<bool, crate::sealer::Unsealed> {
        let Some(function) = self.registry.get(canonical(name)) else {
            return Ok(false);
        };
        let declared = self.registry.declared(function).map_err(Failure::from)?;
        sealer.keyless_arguments(step, &declared.sealed, args)
    }

    /// docs/spec/fields/sealed.yaml, Laid; docs/spec/storage/outbox.md, Parked
    pub(crate) fn seal_laid(
        &self,
        (step, sealer, entropy): (
            &storage::Step<'_>,
            &mut crate::sealer::Sealer,
            &mut seal::Entropy,
        ),
        (name, author): (&str, &crate::calls::Author),
        args: &mut Value,
    ) -> Result<(), Failure> {
        let Some(function) = self.registry.get(canonical(name)) else {
            return Ok(());
        };
        let declared = self.registry.declared(function)?;
        sealer.seal_laid(step, entropy, (&declared.sealed, author), args)
    }

    /// docs/spec/sync/keys.yaml, Resealed; docs/spec/fields/sealed.yaml, Bound, Call
    pub(crate) fn placed(
        &self,
        sealer: &crate::sealer::Sealer,
        push: &storage::push::Push,
    ) -> Vec<(Vec<u8>, crate::sealer::Place)> {
        let mut placed = Vec::new();
        for image in &push.after_images {
            if let storage::push::Image::Value { table, value, .. } = image {
                let row = value.encode();
                if let Ok(found) = sealer.places(table, &row, &mut Vec::new()) {
                    placed.extend(found);
                }
            }
        }
        if let Some(function) = self.registry.get(canonical(&push.function_name))
            && let Ok(declared) = self.registry.declared(function)
        {
            placed.extend(sealer.argued(&declared.sealed, &push.args));
        }
        placed
    }

    /// docs/spec/runtime/dispatch.yaml, Harness
    #[cfg(feature = "counters")]
    pub(crate) fn forge(&mut self, prefix: [u8; 8]) {
        self.ids.forged = Some(prefix);
    }

    pub(crate) fn local(&self, name: &str) -> bool {
        self.registry
            .get(canonical(name))
            .is_some_and(|function| function.placement == Placement::Local)
    }

    /// docs/spec/runtime/kernel.yaml, Woken
    pub(crate) fn wake(&self) -> Option<Wall> {
        self.sleeping.wake().map(Wall::new)
    }

    /// docs/spec/runtime/kernel.yaml, Trimmed
    pub(crate) fn release(&self) {
        if let Some(engine) = self.script.engine() {
            engine.release();
        }
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    pub(crate) fn held(&self) -> value::region::Held {
        self.script.engine().map_or_default(runtime::Engine::held)
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    pub(crate) fn allocated(&self) -> u64 {
        self.script
            .engine()
            .map_or_default(runtime::Engine::allocated)
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    pub(crate) fn memory(&self) -> runtime::Memory {
        self.script.engine().map_or_default(runtime::Engine::memory)
    }

    /// docs/spec/runtime/kernel.yaml, Gauged
    #[cfg(feature = "counters")]
    pub(crate) fn visits(&self) -> u64 {
        self.sleeping.visits()
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    fn draw<const N: usize>(&mut self, based: bool) -> [u8; N] {
        let drawn = if based { [0; 32] } else { self.entropy.read() };
        std::array::from_fn(|at| drawn[at])
    }

    /// docs/spec/runtime/kernel.yaml, Validated
    fn callable(name: &str, function: &Function, call: &Call<'_>) -> Result<(), Fault> {
        let local = function.placement == Placement::Local;
        if function.kind != call.kind {
            return Err(wanted(name, function.kind, call.kind));
        }
        if function.internal && !call.options.internal {
            // docs/spec/runtime/meta.yaml, Internal
            return Err(if local {
                fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    "Internal local functions are only callable from other local functions.",
                )
            } else {
                missing(name)
            });
        }
        Ok(())
    }

    /// docs/spec/runtime/kernel.yaml, Validated
    fn validated(
        store: &storage::Step<'_>,
        validator: &value::Validator,
        args: &Value,
    ) -> Result<(), Fault> {
        let refusal = store.id().hosted().refusal(validator, args);
        match refusal.map_err(authored)? {
            Some(refusal) => Err(fault("EMBEDDED_INVALID_ARGUMENT", &refusal.argument())),
            None => Ok(()),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Validated
    fn arguments(
        cx: &mut Context<'_>,
        seals: bool,
        replicated: bool,
        declared: &Declared,
        call: &Call<'_>,
        given: Option<Value>,
    ) -> Result<(Value, Vec<u8>, crate::sealer::Marked), Refused> {
        let store = cx.store;
        let mut args = given
            .or_else(|| Value::decode(call.args).ok())
            .filter(|args| matches!(args, Value::Object(_)))
            .ok_or_else(|| {
                Refused::from(fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    "The arguments to a Convex function must be an object.",
                ))
            })?;
        // docs/spec/fields/sealed.yaml, Laid
        if call.options.laid {
            cx.sealer
                .unlay(store, &declared.sealed, &mut args)
                .map_err(Refused::from)?;
        }
        // docs/spec/runtime/kernel.yaml, Validated; docs/spec/runtime/value.yaml, Names
        let original =
            call.options.job.is_none() && (!call.options.internal || call.options.push.is_some());
        if original && let Some(name) = reserved(&args) {
            return Err(Refused::from(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!("Field name {name} starts with a '$', which is reserved."),
            )));
        }
        ids::filed(store, &mut args).map_err(authored)?;
        let mut forwarded = None;
        if let Some(walk) = &declared.walk {
            let query = call.kind == Kind::Query;
            let mut unmapped = None;
            let mut rows = Vec::new();
            let mut bind = |tables: &[String], id: &str| -> Result<Option<String>, StorageError> {
                if value::Hosted::decode(id).is_none() {
                    return Ok(None);
                }
                if let Some(local) = ids::reached(store, tables, id)? {
                    return Ok(Some(local).filter(|local| local != id));
                }
                if !query {
                    unmapped.get_or_insert_with(|| tables.join(" or "));
                    rows.extend(tables.iter().map(|table| (table.clone(), id.to_owned())));
                }
                Ok(None)
            };
            walk.rewrite(&mut args, &mut bind).map_err(authored)?;
            if let Some(tables) = unmapped {
                // docs/spec/fields/sealed.yaml, Unkeyed; docs/spec/mutations/online.yaml, Unheld
                let sealed = declared
                    .sealed
                    .iter()
                    .any(|arg| args.get(&arg.name).is_some())
                    && !match cx.sealer.keyless_arguments(store, &declared.sealed, &args) {
                        Err(crate::sealer::Unsealed {
                            unready: Some(Unready::Unmapped(_)),
                            ..
                        }) => false,
                        keyless => keyless.map_err(Refused::from)?,
                    };
                let fault = authored(StorageError::Unheld(format!(
                    "mutation argument references a hosted {tables} id that is not disclosed locally"
                )));
                if sealed {
                    return Err(parked(rows, fault));
                }
                forwarded = Some(Refused {
                    fault,
                    unready: Some(Unready::Unheld),
                });
            }
        }
        // docs/spec/fields/sealed.yaml, Call
        let refused = |failure: Failure| Refused::from(Box::new(failure));
        let (mut attaching, mut marked) = (Vec::new(), Vec::new());
        if seals && original && !declared.sealed.is_empty() {
            (attaching, marked) = cx
                .sealer
                .seal(store, &declared.sealed, &mut args)
                .map_err(Refused::from)?;
        }
        let mut naming = Vec::new();
        if seals && original && replicated && call.kind == Kind::Mutation && cx.sealer.filing() {
            let sealed: Vec<&str> = declared
                .sealed
                .iter()
                .map(|arg| arg.name.as_str())
                .collect();
            naming = crate::sealer::Sealer::name(store, &sealed, &args).map_err(refused)?;
        }
        if let Some(validator) = &declared.args {
            Self::validated(store, validator, &args)?;
        }
        // docs/spec/fields/sealed.yaml, Attached
        cx.sealer
            .attach_all(store, cx.sealing, &attaching)
            .map_err(Refused::from)?;
        crate::sealer::Sealer::name_all(store, &naming).map_err(refused)?;
        // docs/spec/mutations/online.yaml, Unheld; docs/spec/fields/sealed.yaml, Attached
        forwarded.map_or(Ok(()), Err)?;
        let bytes = args.encode();
        Ok((args, bytes, marked))
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    pub(crate) fn call(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        runner: Runner,
        call: &Call<'_>,
        given: Option<Value>,
    ) -> Advanced {
        let mut out = Advanced::default();
        if call.kind == Kind::Action {
            self.start_action(cx, runner, call, &mut out);
        } else {
            let ran = self.sync(cx, call, given);
            out.settled.push(Settled { runner, ran });
        }
        out
    }

    /// docs/spec/runtime/kernel.yaml, Recorded, Broken; docs/spec/storage/end.md, Failed
    fn sync(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        call: &Call<'_>,
        mut given: Option<Value>,
    ) -> Ran {
        let store = cx.store;
        let mut admitted = false;
        let mut ran = None;
        let exit = store.step(&mut |step| {
            admitted = true;
            ran = Some(self.run(&mut cx.lend(step), call, given.take()));
            Ok(())
        });
        if !admitted {
            return Ran::done(Done::Refused(crate::broken::refused(&exit)));
        }
        match (exit, ran) {
            (Ok(()), Some(ran)) => ran,
            // docs/spec/storage/end.md, Sync
            (Err(_), Some(ran)) if matches!(ran.done, Done::Unsettled(..)) => ran,
            (Err(error), _) if error.rereads() => Ran::done(Done::Unread(error)),
            (Err(error), _) => Ran::failed(authored(error)),
            (Ok(()), None) => Ran::failed(authored(StorageError::Ended)),
        }
    }

    /// docs/spec/queries/watches.yaml, Rebuilt
    fn base(store: &storage::Step<'_>, state: &mut State, call: &Call<'_>) -> Result<(), Fault> {
        let Some(rows) = &call.options.base else {
            return Ok(());
        };
        store
            .run()
            .start(RunStart {
                device: true,
                args: None,
                call: None,
                push: None,
            })
            .map_err(authored)?;
        state.based = true;
        store
            .run()
            .base(
                &rows.owned,
                &rows.read.values().flatten().collect::<Vec<_>>(),
            )
            .map_err(authored)
    }

    /// docs/spec/runtime/kernel.yaml, Recorded
    #[expect(
        clippy::unused_result_ok,
        reason = "the run failed with its own error, which the call is answered with"
    )]
    fn run(&mut self, cx: &mut Context<'_>, call: &Call<'_>, given: Option<Value>) -> Ran {
        let name = canonical(call.name).to_owned();
        let Some(function) = self.registry.get(&name) else {
            return Ran::failed(missing(&name));
        };
        if let Err(message) = Self::callable(&name, function, call) {
            return Ran::failed(message);
        }
        let placement = function.placement;
        let contexts = self.registry.replayed(function.context);
        let declared = match self.registry.declared(function) {
            Ok(declared) => declared,
            Err(error) => return Ran::failed(authored(error)),
        };
        let replicated = placement != Placement::Local;
        let prepared = Self::arguments(cx, true, replicated, declared, call, given);
        let (args, bytes, marked) = match prepared {
            Ok(args) => args,
            Err(refused) => {
                return Ran {
                    unready: refused.unready,
                    ..Ran::failed(refused.fault)
                };
            }
        };
        let mut paths = Vec::new();
        if let (Kind::Mutation, Some(walk)) = (call.kind, &declared.walk) {
            walk.references(&args, "", &mut paths);
        }
        paths.sort();
        paths.dedup();
        let argued = if call.kind == Kind::Mutation && cx.sealer.sealing() {
            cx.sealer.argued(&declared.sealed, &args)
        } else {
            Vec::new()
        };
        let merged = declared.merged.clone();
        self.next += 1;
        let based = call.options.base.is_some();
        let request = Hex::encode(&self.draw::<8>(based));
        let mut state = State::new(
            RunId(self.next),
            &name,
            placement,
            Grant {
                identity: call.options.identity.clone(),
                partition: call.options.partition.clone(),
                pins: call.options.pins.clone(),
                job: call.options.job.clone(),
                token: call.options.token.clone(),
            },
            request,
        );
        if call.kind == Kind::Query && placement == Placement::Replicated {
            state.meter.pages();
        }
        if let Err(fault) = Self::base(cx.store, &mut state, call) {
            return Ran::failed(fault);
        }
        for (envelope, place) in argued {
            state.kept.place(&envelope, place);
            state.kept.argued(&envelope);
        }
        state.kept.argue(&args, marked);
        let mut time = cx.now.wall_ms();
        if call.kind == Kind::Mutation {
            let given = (&args, merged.as_slice(), paths.as_slice());
            match Self::start(cx.store, &mut state, call, given, (placement, contexts)) {
                Ok(Started::Run(started)) => time = started,
                Ok(Started::Answered(done)) => return Ran::done(done),
                Err(message) => return Ran::failed(message),
            }
        }
        let seed = match (&call.options.push, call.kind) {
            (Some((mutation_id, _)), Kind::Mutation) if placement != Placement::Local => {
                seed_of(mutation_id.id())
            }
            _ => self.draw(based),
        };
        let met = cx.store.fields().met();
        let executed = self.execute(cx, &mut state, &name, call.kind, &bytes, (seed, time));
        let opened = state.kept.exposed;
        if based || (executed.is_err() && call.kind == Kind::Mutation) {
            cx.store.run().finish(RunFinish::Threw).ok();
        }
        if let Err(message) = executed {
            return Ran {
                opened,
                ..Ran::failed(message)
            };
        }
        if call.kind == Kind::Mutation {
            Ran {
                opened,
                ..self.finish_mutation(cx, state, &name, call)
            }
        } else {
            self.finish_query(cx.store, state, &name, met)
        }
    }

    /// docs/spec/runtime/kernel.yaml, Recorded
    #[inline(never)]
    #[expect(
        clippy::unused_result_ok,
        reason = "the run failed with its own error, which the call is answered with"
    )]
    fn start(
        store: &storage::Step<'_>,
        state: &mut State,
        call: &Call<'_>,
        (args, merged, paths): (&Value, &[(String, String)], &[String]),
        (placement, contexts): (Placement, [usize; 5]),
    ) -> Result<Started, Fault> {
        let device = placement == Placement::Local;
        let push = if device {
            None
        } else {
            call.options.push.as_ref()
        };
        let started = store
            .run()
            .start(RunStart {
                device,
                args: push.is_some().then(|| args.clone()),
                call: call.options.replay.clone(),
                push: push.map(|(mutation_id, push)| RunPush {
                    mutation_id: mutation_id.id().to_owned(),
                    function: push.function.clone(),
                    id_paths: paths.to_vec(),
                    schema_hash: push.schema_hash.clone(),
                    module_graph_hash: push.module_graph_hash.clone(),
                    handed: call.options.handed,
                    declared: merged.to_vec(),
                    parked: matches!(mutation_id, Pushed::Parked(_)),
                }),
            })
            .map_err(authored)?;
        if let Some(mut receipt) = started.receipt {
            if let Some(result) = &mut receipt.result {
                ids::filed(store, result).map_err(authored)?;
            }
            return Ok(Started::Answered(answered(receipt)));
        }
        state.mutating();
        if !device {
            state.replay = push.map(|(mutation_id, _)| Replay {
                created_at: started.time,
                mutation_id: mutation_id.id().to_owned(),
                checkpoints: Vec::new(),
                files: Vec::new(),
            });
            // docs/spec/storage/maintenance.md, Gate
            if let Err(error) = replays(store, state, args, contexts) {
                store.run().finish(RunFinish::Threw).ok();
                return Err(authored(error));
            }
        }
        Ok(Started::Run(started.time))
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn opened<'a>(
        &'a mut self,
        cx: &'a mut Context<'_>,
    ) -> Result<(&'a mut runtime::Engine, Env<'a>), Fault> {
        let Self {
            script,
            registry,
            ids,
            entropy,
            names,
            ..
        } = self;
        names.keep();
        let engine = script.open(Now::from(cx.now))?;
        let env = Env {
            store: cx.store,
            registry,
            ids,
            urls: cx.urls,
            entropy,
            now: cx.now,
            sealer: cx.sealer,
            served: BTreeMap::new(),
            sealing: cx.sealing,
            names,
        };
        Ok((engine, env))
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn execute(
        &mut self,
        cx: &mut Context<'_>,
        state: &mut State,
        name: &str,
        kind: Kind,
        args: &[u8],
        (seed, time): ([u8; 16], f64),
    ) -> Result<Vec<Requested>, Fault> {
        let mono_ms = cx.now.mono_ms();
        let (engine, mut env) = self.opened(cx)?;
        let mut session = Session::new(&mut env, state);
        let run = Run {
            id: session_run(&session),
            function: name,
            kind,
            args,
            seed,
            now: Now {
                wall_ms: time,
                mono_ms,
            },
            bounded: session.state.meter.limited(),
        };
        #[cfg(feature = "counters")]
        let _run = storage::Phase::enter("handler run");
        engine
            .run(&mut session, run)
            .map_err(|error| fault("EMBEDDED_INVARIANT", &error.to_string()))?;
        session.close_streams()?;
        Ok(std::mem::take(&mut session.requests))
    }

    #[inline(never)]
    fn finish_query(
        &mut self,
        store: &storage::Step<'_>,
        mut state: State,
        name: &str,
        met: u64,
    ) -> Ran {
        let unreached =
            store.fields().met() != met && matches!(state.finished, Some(Finished::Returned(_)));
        #[cfg(feature = "counters")]
        let wired = storage::Phase::enter("query reads");
        let reads = reads_of(&mut state, unreached);
        #[cfg(feature = "counters")]
        drop(wired);
        #[cfg(feature = "counters")]
        let _result = storage::Phase::enter("result check");
        let (done, value) = match state.finished.take() {
            Some(Finished::Returned(bytes)) => {
                self.returned(store, name, bytes, false, state.meter.limited())
            }
            Some(Finished::Threw(failure)) => (Done::Threw(failure), None),
            Some(Finished::Exceeded(message)) => (Done::Failed(exceeded(&message)), None),
            None => (
                Done::Failed(fault(
                    "EMBEDDED_INVARIANT",
                    "the handler ended without an outcome",
                )),
                None,
            ),
        };
        Ran {
            done,
            reads: Some(reads),
            commit: None,
            value,
            unready: None,
            members: false,
            unvouched: false,
            opened: false,
        }
    }

    /// docs/spec/runtime/kernel.yaml, Validated
    fn returned(
        &self,
        store: &storage::Step<'_>,
        name: &str,
        bytes: Vec<u8>,
        allow_pending: bool,
        limited: bool,
    ) -> (Done, Option<Value>) {
        match self.checked(store, name, &bytes, allow_pending, limited) {
            Ok(value) => (Done::Returned(bytes), value),
            Err(done) => (done, None),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Validated
    fn checked(
        &self,
        store: &storage::Step<'_>,
        name: &str,
        bytes: &[u8],
        allow_pending: bool,
        limited: bool,
    ) -> Result<Option<Value>, Done> {
        let invariant = || Done::Failed(unread());
        if limited {
            bounded(name, bytes).map_err(Done::Failed)?;
        }
        // docs/spec/mutations/commit/timestamps.yaml, Refused
        if !allow_pending {
            match Value::pending(bytes) {
                Ok(false) => {}
                Ok(true) => {
                    return Err(Done::Failed(fault(
                        "EMBEDDED_INVALID_ARGUMENT",
                        "function return value contains a pending commit timestamp",
                    )));
                }
                Err(_) => return Err(invariant()),
            }
        }
        let returns = match self.registry.get(name) {
            Some(function) => self
                .registry
                .declared(function)
                .map_err(|_| invariant())?
                .returns
                .as_ref(),
            None => None,
        };
        let mut decoded = None;
        if let Some(validator) = returns {
            #[cfg(feature = "counters")]
            crate::DECODED.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
            let Ok(value) = Value::decode(bytes) else {
                return Err(invariant());
            };
            if let Some(refusal) = store
                .id()
                .hosted()
                .refusal(validator, &value)
                .map_err(|error| Done::Failed(authored(error)))?
            {
                return Err(Done::Failed(fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &refusal.returned(),
                )));
            }
            decoded = Some(value);
        }
        Ok(decoded)
    }

    /// docs/spec/fields/sealed.yaml, Image
    fn patched(
        cx: &mut Context<'_>,
        (table, id, root): (&str, &str, bool),
        field: &str,
        value: Value,
    ) -> Result<(), crate::sealer::Unsealed> {
        let mut fields = Object::with_capacity(1);
        fields.insert(field, value);
        cx.store
            .run()
            .write(
                &RunWrite::Patch {
                    table: table.to_owned(),
                    id: id.to_owned(),
                    unset: Vec::new(),
                    root,
                },
                RunRoom {
                    read: usize::MAX,
                    written: usize::MAX,
                    audience: cx.sealer.audienced(table),
                },
                &Value::Object(fields).encode(),
            )
            .map(drop)
            .map_err(|error| crate::sealer::Unsealed::from(*authored(error)))
    }

    /// docs/spec/fields/sealed.yaml, Call
    fn argued(
        cx: &mut Context<'_>,
        kept: &crate::sealer::Kept,
        written: &[Written<'_>],
        args: &mut Option<Value>,
    ) -> Result<Argued, crate::sealer::Unsealed> {
        let staged = |error: StorageError| crate::sealer::Unsealed::from(*authored(error));
        let mut argued: Argued = FxHashMap::default();
        for (n, argument, plain) in kept.arguments() {
            let named = match &argument.audience {
                Some(row) => crate::sealer::named(cx.store, &argument.table, row)
                    .map_err(staged)?
                    .map(|row| (argument.table.clone(), row)),
                None => written
                    .iter()
                    .find(|each| each.4 == n)
                    .or_else(|| written.first())
                    .and_then(|each| each.5.clone()),
            };
            let Some(audience) = named else {
                return Err(crate::sealer::refused(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!(
                        "sealed argument {} names no audience, and its run wrote no sealed value to a row of one",
                        argument.name
                    ),
                )
                .into());
            };
            let value = cx
                .sealer
                .seal_argument(cx.store, cx.sealing, argument, &audience.1, plain)?
                .map_or_else(|| plain.clone(), Value::Bytes);
            if let Some(Value::Object(object)) = args.as_mut() {
                object.insert(argument.name.as_str(), value.clone());
            }
            argued.insert(n, (value, audience));
        }
        Ok(argued)
    }

    /// docs/spec/fields/sealed.yaml, Audience; docs/spec/sync/peers.yaml, Departed
    fn resealed(
        cx: &mut Context<'_>,
        audienced: Vec<(String, String, Value, bool)>,
        images: &mut Vec<storage::SealedImage>,
    ) -> Result<(), crate::sealer::Unsealed> {
        let staged = |error: StorageError| crate::sealer::Unsealed::from(*authored(error));
        let patch = Self::patched;
        for (table, id, before, root) in audienced {
            let Some(row) = cx.store.run().read(&table, &id).map_err(staged)? else {
                continue;
            };
            let Ok(after) = Value::decode(&row.row) else {
                continue;
            };
            for (field, met, envelope) in cx
                .sealer
                .reseal(cx.store, cx.sealing, &table, &before, &after)?
            {
                patch(
                    cx,
                    (&table, &id, root),
                    &field,
                    Value::Bytes(envelope.clone()),
                )?;
                images.push(storage::SealedImage {
                    table: table.clone(),
                    row: id.clone(),
                    field,
                    reads: vec![value::Domain::VALUE.hash(&met)],
                    envelope,
                });
            }
        }
        Ok(())
    }

    /// docs/spec/fields/sealed.yaml, Image, Audience
    fn written<'k>(
        cx: &mut Context<'_>,
        kept: &'k crate::sealer::Kept,
    ) -> Result<Vec<Written<'k>>, crate::sealer::Unsealed> {
        let staged = |error: StorageError| crate::sealer::Unsealed::from(*authored(error));
        let mut written: Vec<Written<'k>> = Vec::with_capacity(kept.written.len());
        for (table, id, field) in &kept.written {
            let Some(row) = cx.store.run().read(table, id).map_err(staged)? else {
                continue;
            };
            let Ok(after) = Value::decode(&row.row) else {
                continue;
            };
            let n = match after.get(field) {
                Some(Value::Bytes(held)) => crate::sealer::marked(held),
                // docs/spec/fields/sealed.yaml, Audience, Image
                Some(plain) => {
                    cx.sealer
                        .plain_written(cx.store, cx.sealing, (table, field), &after, plain)?;
                    None
                }
                None => None,
            };
            let Some(n) = n else {
                continue;
            };
            let audience = cx
                .sealer
                .audience_at(cx.store, (table, field), &after)
                .map_err(crate::sealer::Unsealed::from)?;
            written.push((table, id, field, after, n, audience));
        }
        Ok(written)
    }

    /// docs/spec/runtime/kernel.yaml, Recorded; docs/spec/fields/sealed.yaml, Image; docs/spec/sync/peers.yaml, Departed
    #[inline(never)]
    fn sealed(
        cx: &mut Context<'_>,
        state: &mut State,
    ) -> Result<(Vec<storage::SealedImage>, Option<Value>), crate::sealer::Unsealed> {
        let audienced = std::mem::take(&mut state.audienced);
        let mut kept = std::mem::take(&mut state.kept);
        if state.replay.is_none() {
            return Ok((Vec::new(), None));
        }
        let mut images = Vec::new();
        let patch = Self::patched;
        let mut args = kept.args();
        let written = Self::written(cx, &kept)?;
        let argued = Self::argued(cx, &kept, &written, &mut args)?;
        for (table, id, field, after, n, audience) in written {
            if let Some((value, at)) = argued.get(&n) {
                // docs/spec/fields/sealed.yaml, Bound
                let bound = kept
                    .argument(n)
                    .is_none_or(|argument| argument.placed == (table.clone(), field.clone()));
                if audience.as_ref() == Some(at) && (bound || !matches!(value, Value::Bytes(_))) {
                    patch(cx, (table, id, true), field, value.clone())?;
                    continue;
                }
                let Value::Bytes(envelope) = value else {
                    return Err(crate::sealer::refused(
                        "EMBEDDED_INVALID_ARGUMENT",
                        &format!("{table}.{field} is written a keyless audience's argument in another audience"),
                    )
                    .into());
                };
                let Some(plain) = kept.plain(n).map(|(plain, _)| plain) else {
                    continue;
                };
                let Some(sealed) =
                    cx.sealer
                        .seal_written(cx.store, cx.sealing, (table, field), &after, plain)?
                else {
                    return Err(crate::sealer::refused(
                        "EMBEDDED_INVALID_ARGUMENT",
                        &format!("{table}.{field} is written a keyed audience's argument in a keyless one"),
                    )
                    .into());
                };
                patch(cx, (table, id, true), field, Value::Bytes(sealed.clone()))?;
                images.push(storage::SealedImage {
                    table: table.clone(),
                    row: id.clone(),
                    field: field.clone(),
                    reads: vec![value::Domain::VALUE.hash(envelope)],
                    envelope: sealed,
                });
                continue;
            }
            let Some((plain, inputs)) = kept.computed(n) else {
                continue;
            };
            let reads = inputs.reads.as_slice();
            // docs/spec/fields/sealed.yaml, Opened, Call
            if !inputs.enveloped
                && !inputs.argued.is_empty()
                && inputs.argued.iter().all(|at| {
                    argued
                        .get(at)
                        .is_some_and(|(value, _)| !matches!(value, Value::Bytes(_)))
                })
            {
                cx.sealer
                    .plain_written(cx.store, cx.sealing, (table, field), &after, plain)?;
                patch(cx, (table, id, true), field, plain.clone())?;
                continue;
            }
            let sealed =
                cx.sealer
                    .seal_written(cx.store, cx.sealing, (table, field), &after, plain)?;
            // docs/spec/fields/sealed.yaml, Audience, Image, Opened
            let Some(envelope) = sealed else {
                return Err(crate::sealer::refused(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!(
                        "{table}.{field} is written plain to a keyless audience from a ctx.open over sealed inputs"
                    ),
                )
                .into());
            };
            patch(cx, (table, id, true), field, Value::Bytes(envelope.clone()))?;
            images.push(storage::SealedImage {
                table: table.clone(),
                row: id.clone(),
                field: field.clone(),
                reads: reads.to_vec(),
                envelope,
            });
        }
        Self::resealed(cx, audienced, &mut images)?;
        Ok((images, args))
    }

    /// docs/spec/runtime/kernel.yaml, Recorded
    #[expect(
        clippy::unused_result_ok,
        reason = "the run failed with its own error, which the call is answered with"
    )]
    #[expect(
        clippy::too_many_lines,
        reason = "one commit: its rows, effects, push, timestamp and the memberships it removed"
    )]
    #[inline(never)]
    fn finish_mutation(
        &mut self,
        cx: &mut Context<'_>,
        mut state: State,
        name: &str,
        call: &Call<'_>,
    ) -> Ran {
        let recorded = call.options.replay.is_some();
        let finished = state.outcome();
        let failure = |cx: &Context<'_>| {
            cx.store.run().finish(RunFinish::Threw).ok();
        };
        // docs/spec/mutations/online.yaml, Woken
        if let Some(pages) = cx.pages
            && call.options.push.is_some()
            && !state.forwarded
            && state.unready.is_none()
            && matches!(finished, Some(Finished::Returned(_) | Finished::Threw(_)))
        {
            let waits = cx
                .store
                .result()
                .unconfirmed(&state.tracker.seen(), &|page| pages.page_stand(page));
            match waits {
                Ok(None) => {}
                Ok(Some(dormant)) => {
                    failure(cx);
                    return Ran {
                        unready: Some(Unready::Dormant(dormant)),
                        ..Ran::done(Done::Failed(authored(StorageError::Unheld(
                            name.to_owned(),
                        ))))
                    };
                }
                Err(error) => {
                    failure(cx);
                    return Ran::failed(authored(error));
                }
            }
        }
        let bytes = match finished {
            Some(Finished::Returned(_) | Finished::Threw(_)) if state.forwarded => {
                failure(cx);
                return Ran::threw(
                    authored(StorageError::Unheld(name.to_owned())),
                    state.members,
                );
            }
            Some(Finished::Returned(bytes)) => bytes,
            Some(Finished::Threw(failed))
                if state.unready.is_some() && failed.code.as_deref() == Some("EMBEDDED_UNHELD") =>
            {
                failure(cx);
                return Ran {
                    unready: state.unready.take(),
                    ..Ran::done(Done::Threw(failed))
                };
            }
            Some(Finished::Threw(failed)) => {
                failure(cx);
                return Ran {
                    unvouched: state.tracker.unvouched,
                    ..Ran::threw(failed, state.members)
                };
            }
            Some(Finished::Exceeded(message)) => {
                failure(cx);
                return Ran::failed(exceeded(&message));
            }
            None => {
                failure(cx);
                return Ran::failed(fault(
                    "EMBEDDED_INVARIANT",
                    "the handler ended without an outcome",
                ));
            }
        };
        let value = match self.checked(cx.store, name, &bytes, true, state.meter.limited()) {
            Ok(Some(value)) => value,
            Ok(None) => Value::decode(&bytes).unwrap_or(Value::Null),
            Err(other) => {
                failure(cx);
                return Ran::done(other);
            }
        };
        let (sealed, sealed_args) = match Self::sealed(cx, &mut state) {
            Ok(sealed) => sealed,
            Err(unsealed) => {
                failure(cx);
                return Ran {
                    unready: unsealed.unready,
                    ..Ran::threw(unsealed.failure, state.members)
                };
            }
        };
        let borne = state.meter.born().map_or(Ok(0), |(born, seats)| {
            let rows: Vec<_> = born.keys().collect();
            cx.sealer
                .borne_by(cx.store, (&rows, seats), &|row| born.contains_key(row))
        });
        if let Err(error) = borne.and_then(|roots| state.meter.rooted(roots)) {
            failure(cx);
            return Ran::threw(authored(error), state.members);
        }
        let now_ms = cx.now.now_ms();
        let (pushed, mut carried) = state.pushed();
        if let Some(carried) = carried.as_mut() {
            carried.sealed = sealed;
            carried.args = sealed_args;
        }
        let (files, file_deletes) = state.effects.files_kept();
        let effects = RunEffects {
            schedules: state.effects.schedules.take(),
            cancels: state.effects.cancels.take(),
            file_deletes,
            files,
            completes: call.options.job.as_ref().map(|job| JobCompletion {
                job_id: job.clone(),
                now_ms,
            }),
            uploads: state.effects.uploads,
            pushed: carried,
            read: state.tracker.rows(),
        };
        let scheduled = !effects.schedules.is_empty() || !effects.cancels.is_empty();
        let removed = !effects.cancels.is_empty() || !effects.file_deletes.is_empty();
        let systems = system_rows(&effects);
        let commit_ts = pending(&value);
        let (store, rooms) = (cx.store, &mut *cx.rooms);
        let mut projected = None;
        let framing = rooms.framing();
        let project: &mut storage::room::Projector<'_> = &mut |event, mutation, written| {
            projected = Some(rooms.committed(event, (mutation, written), removed)?);
            Ok(())
        };
        let declared = &*cx.sealer;
        let audience = |table: &str, field: &str| declared.audienced(table) == Some(field);
        let finished = store.run().projected(
            RunFinish::Returned {
                result: recorded.then(|| value.clone()),
                commit_ts,
                effects,
                changes: true,
            },
            framing.then_some((project, &audience)),
        );
        let finished = match finished {
            Ok(finished) => finished,
            // docs/spec/storage/end.md, Sync
            Err(StorageError::CommitIndeterminate(_)) if !commit_ts && store.ended() => {
                return Ran::done(Done::Unsettled(bytes, pushed));
            }
            Err(error) => {
                return Ran::failed(authored(error));
            }
        };
        // docs/spec/sync/peers.yaml, Projected
        let rendered = match projected {
            Some((rendered, landing)) => {
                rooms.publish(landing);
                rendered
            }
            None => remote::link::room::Moved::default(),
        };
        let resolved = commit_ts;
        let bytes = match (commit_ts, finished.commit_ts) {
            (true, Some(at)) => match Value::resolve(&bytes, at) {
                Ok(resolved) => resolved,
                Err(_) => bytes,
            },
            (true, None) => {
                return Ran::failed(fault(
                    "EMBEDDED_INVARIANT",
                    "storage committed db.vars.commitTs without returning its allocated timestamp",
                ));
            }
            _ => bytes,
        };
        let change = watch_change(finished.changes, finished.changed_tables, systems);
        Ran {
            done: Done::Returned(bytes),
            reads: None,
            commit: Some(Commit {
                change,
                scheduled,
                pushed,
                removed: std::mem::take(&mut state.removed),
                moved: std::mem::take(&mut state.moved),
                rendered,
            }),
            value: (!resolved).then_some(value),
            unready: None,
            members: false,
            unvouched: false,
            opened: false,
        }
    }
}

/// docs/spec/runtime/kernel.yaml, Recorded
pub(crate) fn system_row(table: &str, id: String) -> WatchedDoc {
    WatchedDoc {
        table: table.to_owned(),
        id,
        doc: None,
        fields: None,
    }
}

/// docs/spec/runtime/kernel.yaml, Recorded
fn system_rows(effects: &RunEffects) -> Vec<WatchedDoc> {
    let jobs = effects
        .schedules
        .iter()
        .map(|job| job.job_id.as_str())
        .chain(effects.cancels.iter().map(|job| job.job_id.as_str()))
        .chain(effects.completes.iter().map(|job| job.job_id.as_str()))
        .map(|job| system_row("_scheduled_jobs", job.to_owned()));
    let files = effects
        .file_deletes
        .iter()
        .map(String::as_str)
        .chain(
            effects
                .files
                .iter()
                .map(|(file, _)| file.storage_id.as_str()),
        )
        .map(|file| system_row("_storage", file.to_owned()));
    jobs.chain(files).collect()
}

fn watch_change(
    rows: Vec<storage::RunChange>,
    tables: Vec<String>,
    systems: Vec<WatchedDoc>,
) -> WatchChange {
    let mut change = WatchChange {
        tables: Vec::new(),
        rows: systems,
    };
    for row in rows {
        change.rows.push(WatchedDoc {
            table: row.table,
            id: row.id,
            doc: if row.op == RowChangeOp::Write {
                row.row
            } else {
                None
            },
            fields: row.fields,
        });
    }
    for table in tables {
        if table.starts_with('_')
            && !matches!(table.as_str(), "_scheduled_jobs" | "_storage")
            && !change.tables.contains(&table)
            && !change.rows.iter().any(|row| row.table == table)
        {
            change.tables.push(table);
        }
    }
    change
}

/// docs/spec/runtime/kernel.yaml, Recorded
enum Started {
    Run(f64),
    Answered(Done),
}

fn session_run(session: &Session<'_, '_>) -> RunId {
    session.state.run
}

fn text<'v>(value: &'v Value, name: &str) -> Option<&'v str> {
    value.get(name).and_then(Value::as_str)
}

/// docs/spec/runtime/tabs.yaml, Receipt; docs/spec/sync/hosted.yaml, Handoff
pub(crate) fn answered(receipt: storage::MutationRecord) -> Done {
    match receipt.status {
        MutationStatus::Committed => Done::Returned(receipt.result.unwrap_or(Value::Null).encode()),
        MutationStatus::Failed => Done::Kept(Box::new(receipt.error.map_or_else(
            || Failure::plain(format!("mutation failed: {}", receipt.mutation_id)),
            |recorded| unrecorded(&recorded),
        ))),
        MutationStatus::Sent => Done::Failed(Box::new(crate::hosted::lost())),
    }
}

pub(crate) fn keep(
    store: &storage::Step<'_>,
    client: &str,
    mutation: &str,
    answer: &binding::CoreAnswer,
) -> Result<(), StorageError> {
    let receipt = store.mutation();
    let receipt = receipt.receipt();
    match answer {
        binding::CoreAnswer::Returned { value } => {
            let value = Value::decode(value).unwrap_or(Value::Null);
            receipt.answer(client, mutation, Ok(&value))
        }
        binding::CoreAnswer::Threw { failure } => {
            receipt.answer(client, mutation, Err(&record(failure)))
        }
        _ => Ok(()),
    }
}

/// docs/spec/runtime/kernel.yaml, Recorded
fn unrecorded(recorded: &str) -> Failure {
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(recorded) else {
        return Failure::plain(recorded);
    };
    let text = |name: &str| parsed.get(name)?.as_str().map(str::to_owned);
    let data = parsed
        .get("data")
        .and_then(|data| storage::json::value(&data.to_string()).ok());
    let code = text("code");
    if code.is_none() && data.is_some() {
        return Failure {
            data,
            ..Failure::plain("")
        };
    }
    Failure {
        data,
        refusal: text("refusal"),
        name: text("name").filter(|_| code.is_none()),
        code,
        ..Failure::plain(text("message").unwrap_or_else(|| recorded.to_owned()))
    }
}

/// docs/spec/runtime/kernel.yaml, Awaited
pub(crate) struct Rejected(Fault);

impl From<Fault> for Rejected {
    fn from(failure: Fault) -> Self {
        Self(failure)
    }
}

/// docs/spec/runtime/kernel.yaml, Awaited, Loaded
enum Nested {
    Answered(Result<Value, Rejected>),
    Parked(Parked),
}

/// docs/spec/runtime/kernel.yaml, Awaited
enum Performed {
    Now(Result<Value, Rejected>),
    Wait(Wait),
    /// docs/spec/runtime/kernel.yaml, Awaited
    Asleep,
    /// docs/spec/runtime/kernel.yaml, Loaded
    Parked(Parked),
}

impl Handlers {
    /// docs/spec/runtime/kernel.yaml, Awaited
    fn start_action(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        runner: Runner,
        call: &Call<'_>,
        out: &mut Advanced,
    ) {
        match cx.step(|cx| self.open_action(cx, call)) {
            Err(message) => out.settled.push(Settled {
                runner,
                ran: Ran::failed(message),
            }),
            Ok((run, state, requests)) => {
                self.runs.insert(run, Active { runner, state });
                self.drive(cx, run, requests, out);
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn open_action(
        &mut self,
        cx: &mut Context<'_>,
        call: &Call<'_>,
    ) -> Result<(u64, State, Vec<Requested>), Fault> {
        let name = canonical(call.name).to_owned();
        let prepared = match self.registry.get(&name) {
            None => Err(missing(&name)),
            Some(function) => Self::callable(&name, function, call)
                .and_then(|()| {
                    if function.placement == Placement::Local {
                        Ok(())
                    } else {
                        Err(fault(
                            "EMBEDDED_INVALID_ARGUMENT",
                            &format!(
                                "{name} runs on the deployment; the device runs local actions."
                            ),
                        ))
                    }
                })
                .and_then(|()| self.registry.declared(function).map_err(authored))
                .and_then(|declared| {
                    Self::arguments(cx, false, false, declared, call, None)
                        .map_err(|refused| refused.fault)
                })
                .map(|args| (args, function.placement)),
        };
        let ((_, bytes, _), placement) = prepared?;
        self.next += 1;
        let run = self.next;
        let request = Hex::encode(&self.draw::<8>(false));
        let mut state = State::new(
            RunId(run),
            &name,
            placement,
            Grant {
                identity: call.options.identity.clone(),
                partition: call.options.partition.clone(),
                pins: Pins::default(),
                job: call.options.job.clone(),
                token: call.options.token.clone(),
            },
            request,
        );
        let mut seed = [0u8; 16];
        seed.copy_from_slice(&self.entropy.read()[..16]);
        let time = cx.now.wall_ms();
        let requests = self.execute(cx, &mut state, &name, Kind::Action, &bytes, (seed, time))?;
        Ok((run, state, requests))
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn drive(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        run: u64,
        requests: Vec<Requested>,
        out: &mut Advanced,
    ) {
        let mut queue: VecDeque<Requested> = requests.into();
        loop {
            if self
                .runs
                .get(&run)
                .is_some_and(|active| active.state.finished.is_some())
            {
                self.settle(cx, run, out);
                return;
            }
            let Some(request) = queue.pop_front() else {
                return;
            };
            match self.perform(cx, run, &request, out) {
                Performed::Wait(wait) => out.waits.push(wait),
                Performed::Parked(parked) => out.parked.push(parked),
                Performed::Asleep => {}
                Performed::Now(answer) => match self.resume(cx, run, request.effect, &answer) {
                    Ok(more) => queue.extend(more),
                    Err(failure) => {
                        self.fail(run, failure, out);
                        return;
                    }
                },
            }
        }
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn fail(&mut self, run: u64, failure: Fault, out: &mut Advanced) {
        if let Some(active) = self.runs.remove(&run) {
            out.settled.push(Settled {
                runner: active.runner,
                ran: Ran {
                    opened: active.state.kept.exposed,
                    ..Ran::failed(failure)
                },
            });
        }
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn settle(&mut self, cx: &mut Context<'_, EmbeddedStore>, run: u64, out: &mut Advanced) {
        let Some(mut active) = self.runs.remove(&run) else {
            return;
        };
        let name = active
            .state
            .frames
            .first()
            .map_or_else(String::new, |frame| frame.name.clone());
        let done = match active.state.finished.take() {
            Some(Finished::Returned(bytes)) => {
                let limited = active.state.meter.limited();
                cx.step(|cx| Ok(self.returned(cx.store, &name, bytes, false, limited).0))
                    .unwrap_or_else(Done::Failed)
            }
            Some(Finished::Threw(failure)) => Done::Threw(failure),
            Some(Finished::Exceeded(message)) => Done::Failed(exceeded(&message)),
            None => Done::Failed(fault(
                "EMBEDDED_INVARIANT",
                "the action ended without an outcome",
            )),
        };
        out.settled.push(Settled {
            runner: active.runner,
            ran: Ran {
                opened: active.state.kept.exposed,
                ..Ran::done(done)
            },
        });
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn resume(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        run: u64,
        effect: runtime::Effect,
        answer: &Result<Value, Rejected>,
    ) -> Result<Vec<Requested>, Fault> {
        let Some(mut active) = self.runs.remove(&run) else {
            return Ok(Vec::new());
        };
        let requests = cx.step(|cx| self.completed(cx, &mut active.state, effect, answer));
        self.runs.insert(run, active);
        requests
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn completed(
        &mut self,
        cx: &mut Context<'_>,
        state: &mut State,
        effect: runtime::Effect,
        answer: &Result<Value, Rejected>,
    ) -> Result<Vec<Requested>, Fault> {
        let now = Now::from(cx.now);
        let (engine, mut env) = self.opened(cx)?;
        let mut session = Session::new(&mut env, state);
        let completed = match answer {
            Ok(value) => {
                let bytes = value.encode();
                engine.complete(&mut session, now, effect, Ok(&bytes))
            }
            Err(Rejected(failure)) => {
                let data = failure.data.as_ref().map(Value::encode);
                engine.complete(
                    &mut session,
                    now,
                    effect,
                    Err(runtime::Rejected {
                        name: thrown_name(failure),
                        code: failure.code.as_deref(),
                        refusal: failure.refusal.as_deref(),
                        message: if data.is_some() && failure.code.is_none() {
                            "ConvexError"
                        } else {
                            &failure.message
                        },
                        data: data.as_deref(),
                    }),
                )
            }
        };
        completed.map_err(|error| fault("EMBEDDED_INVARIANT", &error.to_string()))?;
        session.close_streams()?;
        Ok(std::mem::take(&mut session.requests))
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    pub(crate) fn complete(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        run: u64,
        effect: u64,
        answer: &Result<Value, Rejected>,
    ) -> Advanced {
        let mut out = Advanced::default();
        self.sleeping.remove(run, effect);
        match self.resume(cx, run, runtime::Effect(effect), answer) {
            Ok(requests) => self.drive(cx, run, requests, &mut out),
            Err(failure) => self.fail(run, failure, &mut out),
        }
        out
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    pub(crate) fn wake_due(&mut self, cx: &mut Context<'_, EmbeddedStore>) -> Advanced {
        let mut out = Advanced::default();
        let now = cx.now.wall_ms();
        let due = self.sleeping.take_due(now);
        for (run, effect) in due {
            match self.resume(cx, run, runtime::Effect(effect), &Ok(Value::Null)) {
                Ok(requests) => self.drive(cx, run, requests, &mut out),
                Err(failure) => self.fail(run, failure, &mut out),
            }
        }
        out
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    pub(crate) fn running(&self) -> bool {
        !self.runs.is_empty()
    }

    fn perform(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        run: u64,
        request: &Requested,
        out: &mut Advanced,
    ) -> Performed {
        let argument = &request.argument;
        let effect = request.effect.0;
        match request.op {
            0 => Performed::Wait(Wait {
                run,
                effect,
                request: argument.clone(),
            }),
            1 => {
                let until = match argument.get("until") {
                    Some(Value::Float64(until)) => *until,
                    _ => 0.0,
                };
                if until <= cx.now.wall_ms() {
                    return Performed::Now(Ok(Value::Null));
                }
                self.sleeping.insert(run, effect, until);
                Performed::Asleep
            }
            2 => match self.call_effect(cx, run, request, None, out) {
                Nested::Answered(answer) => Performed::Now(answer),
                Nested::Parked(parked) => Performed::Parked(parked),
            },
            3 => Performed::Now(
                cx.step(|cx| self.schedule_effect(cx, run, argument, out))
                    .map_err(Rejected::from),
            ),
            4 => Performed::Now(
                cx.step(|cx| Self::cancel_effect(cx, argument, out))
                    .map_err(Rejected::from),
            ),
            5 => Performed::Now(
                cx.step(|cx| self.store_effect(cx, argument, out))
                    .map_err(Rejected::from),
            ),
            6 => Performed::Now(
                cx.step(|cx| Self::get_effect(cx, argument))
                    .map_err(Rejected::from),
            ),
            7 => Performed::Now(
                cx.step(|cx| Self::chunk_effect(cx, argument))
                    .map_err(Rejected::from),
            ),
            8 => Performed::Now(
                cx.step(|cx| vector::search(cx.store, argument))
                    .map_err(Rejected::from),
            ),
            op => Performed::Now(Err(
                fault("EMBEDDED_INVARIANT", &format!("no effect {op}")).into()
            )),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn call_effect(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        run: u64,
        request: &Requested,
        waited: Option<String>,
        out: &mut Advanced,
    ) -> Nested {
        let argument = &request.argument;
        let Some(active) = self.runs.get(&run) else {
            return Nested::Answered(Ok(Value::Null));
        };
        if cx.standing != active.state.partition {
            return Nested::Answered(Err(fault(
                "EMBEDDED_RUNTIME",
                "The store moved to another identity partition while this work ran; it was not applied.",
            ).into()));
        }
        let kind = match text(argument, "kind") {
            Some("mutation") => Kind::Mutation,
            Some("action") => Kind::Action,
            _ => Kind::Query,
        };
        let Some(named) = text(argument, "name") else {
            return Nested::Answered(Err(fault(
                "EMBEDDED_UNSUPPORTED",
                "Unsupported component function reference: a call names a function by its path.",
            )
            .into()));
        };
        let name = canonical(named).to_owned();
        let args = argument
            .get("args")
            .cloned()
            .unwrap_or_else(|| Value::Object(Object::new()))
            .encode();
        let (identity, partition, token) = (
            active.state.identity.clone(),
            active.state.partition.clone(),
            active.state.token.clone(),
        );
        let options = Options {
            internal: true,
            partition,
            identity,
            token,
            push: self.nested_push(kind, &name, waited),
            ..Options::default()
        };
        let call = Call {
            name: &name,
            kind,
            args: &args,
            options,
        };
        if kind == Kind::Action {
            return Nested::Answered(Err(fault(
                "EMBEDDED_UNSUPPORTED",
                "A device action does not run another action yet.",
            )
            .into()));
        }
        let mutation = call
            .options
            .push
            .as_ref()
            .map(|(pushed, _)| pushed.id().to_owned());
        let mut ran = self.sync(cx, &call, None);
        if let Some(active) = self.runs.get_mut(&run) {
            active.state.kept.exposed |= ran.opened;
        }
        if let Some(commit) = ran.commit.take() {
            out.commits.push(commit);
        }
        let value = match ran.done {
            Done::Returned(bytes) => match ran.value {
                Some(value) => Ok(value),
                None => Value::decode(&bytes)
                    .map_err(|_| fault("EMBEDDED_INVARIANT", "a call answered no value").into()),
            },
            Done::Threw(failure) | Done::Failed(failure) | Done::Kept(failure) => match ran.unready
            {
                // docs/spec/runtime/kernel.yaml, Loaded
                Some(
                    loading @ (Unready::Unlanded
                    | Unready::Unmapped(_)
                    | Unready::Dormant(_)
                    | Unready::Shared),
                ) if let Some(mutation) = mutation => {
                    return Nested::Parked(Parked {
                        run,
                        request: request.clone(),
                        loading,
                        failure,
                        mutation,
                        name,
                        args,
                    });
                }
                _ => Err(failure.into()),
            },
            Done::Unread(error) => Err(authored(error).into()),
            Done::Refused(reason) => Err(authored(reason.error()).into()),
            Done::Unsettled(..) => Err(authored(crate::indeterminate()).into()),
        };
        Nested::Answered(value.and_then(|value| self.delivered(cx, run, value)))
    }

    /// docs/spec/fields/sealed.yaml, Delivered, Quoted
    fn delivered(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        run: u64,
        mut value: Value,
    ) -> Result<Value, Rejected> {
        if cx.sealer.sealing() {
            let opened = cx
                .step(|cx| Ok(cx.sealer.open(cx.store, &mut value)))?
                .map_err(|failure| Rejected::from(Box::new(failure)))?;
            if let Some(active) = self.runs.get_mut(&run) {
                active.state.kept.exposed |= opened;
            }
        }
        Ok(value)
    }

    /// docs/spec/runtime/kernel.yaml, Awaited; docs/spec/storage/outbox.md, Parked
    fn nested_push(
        &mut self,
        kind: Kind,
        name: &str,
        waited: Option<String>,
    ) -> Option<(Pushed, Push)> {
        let placement = self.registry.get(name).map(|function| function.placement);
        if kind != Kind::Mutation || placement != Some(Placement::Replicated) {
            return None;
        }
        let pushed = match waited {
            Some(waited) => Pushed::Parked(waited),
            None => Pushed::Minted(format!(
                "action_{}",
                Hex::encode(&self.entropy.read()[..12])
            )),
        };
        Some((
            pushed,
            Push {
                function: name.to_owned(),
                schema_hash: self.schema_hash.clone(),
                module_graph_hash: self.module_graph_hash.clone(),
            },
        ))
    }

    /// docs/spec/runtime/kernel.yaml, Loaded; docs/spec/storage/outbox.md, Parked
    pub(crate) fn rerun(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        parked: Parked,
    ) -> (Advanced, Rerun) {
        let mut out = Advanced::default();
        if !self.runs.contains_key(&parked.run) {
            return (out, Rerun::Ended);
        }
        let Parked {
            run,
            request,
            mutation,
            ..
        } = parked;
        let rerun = match self.call_effect(cx, run, &request, Some(mutation), &mut out) {
            Nested::Parked(parked) => Rerun::Parked(parked),
            Nested::Answered(answer) => {
                let answered = match &answer {
                    Ok(value) => binding::CoreAnswer::Returned {
                        value: value.encode(),
                    },
                    Err(Rejected(failure)) => binding::CoreAnswer::Threw {
                        failure: (**failure).clone(),
                    },
                };
                match self.resume(cx, run, request.effect, &answer) {
                    Ok(more) => self.drive(cx, run, more, &mut out),
                    Err(failure) => self.fail(run, failure, &mut out),
                }
                Rerun::Answered(answered)
            }
        };
        (out, rerun)
    }

    /// docs/spec/runtime/kernel.yaml, Loaded
    pub(crate) fn refuse(
        &mut self,
        cx: &mut Context<'_, EmbeddedStore>,
        parked: Parked,
    ) -> Advanced {
        self.complete(
            cx,
            parked.run,
            parked.request.effect.0,
            &Err(Rejected(parked.failure)),
        )
    }

    fn schedule_effect(
        &mut self,
        cx: &mut Context<'_>,
        run: u64,
        argument: &Value,
        out: &mut Advanced,
    ) -> Result<Value, Fault> {
        let name = text(argument, "name").ok_or_else(|| {
            fault(
                "EMBEDDED_UNSUPPORTED",
                "A scheduled function is named by its path.",
            )
        })?;
        let function = self.registry.get(canonical(name));
        if function.is_none() && self.registry.hosted(canonical(name)).is_none() {
            return Err(missing(name));
        }
        // docs/spec/mutations/nested.yaml, Staged
        let Some(function) = function.filter(|function| function.placement == Placement::Local)
        else {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &format!(
                    "{name} is not a local function: a local function schedules local functions."
                ),
            ));
        };
        let kind = match function.kind {
            Kind::Mutation => ScheduledFunctionKind::Mutation,
            Kind::Action => ScheduledFunctionKind::Action,
            Kind::Query => {
                return Err(fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    &format!("{name} cannot be scheduled locally."),
                ));
            }
        };
        let ts = match argument.get("ts") {
            Some(Value::Float64(ts)) => *ts,
            _ => {
                return Err(fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    "The invoke time must be a Date or a finite timestamp",
                ));
            }
        };
        let _ = run;
        let now = cx.now.now_ms();
        #[expect(clippy::cast_possible_truncation, reason = "a time in milliseconds")]
        let due = (ts * 1000.0).trunc() as i64;
        let job = storage::ScheduledJob::pending(
            (self.ids)
                .fresh(cx.store, "_scheduled_functions")
                .map_err(authored)?,
            (kind, name),
            argument
                .get("args")
                .cloned()
                .unwrap_or_else(|| Value::Object(Object::new())),
            (due, now),
        );
        cx.store.schedule().write(&job).map_err(authored)?;
        out.commits.push(Commit::effect(
            WatchChange {
                tables: Vec::new(),
                rows: vec![system_row("_scheduled_jobs", job.job_id.clone())],
            },
            true,
        ));
        Ok(Value::String(job.job_id))
    }

    fn cancel_effect(
        cx: &mut Context<'_>,
        argument: &Value,
        out: &mut Advanced,
    ) -> Result<Value, Fault> {
        let id = text(argument, "id").unwrap_or("");
        let canceled = cx
            .store
            .schedule()
            .cancel(id, cx.now.now_ms(), true)
            .map_err(authored)?;
        out.commits.push(Commit::effect(
            WatchChange {
                tables: Vec::new(),
                rows: canceled
                    .into_iter()
                    .map(|job| system_row("_scheduled_jobs", job.job_id))
                    .collect(),
            },
            true,
        ));
        Ok(Value::Null)
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn store_effect(
        &mut self,
        cx: &mut Context<'_>,
        argument: &Value,
        out: &mut Advanced,
    ) -> Result<Value, Fault> {
        let Some(Value::Bytes(bytes)) = argument.get("bytes") else {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                "store() expects a Blob.",
            ));
        };
        let mut bits = [0; 16];
        bits.copy_from_slice(&self.entropy.read()[..16]);
        let storage_id = value::Minted {
            table: "_storage",
            bits,
        }
        .text();
        let stage = cx.store.stage().open().map_err(authored)?;
        for piece in bytes.chunks(stage.chunk.max(1)) {
            if let Err(error) = cx.store.stage().append(stage.stage, piece) {
                cx.store.stage().discard(stage.stage);
                return Err(authored(error));
            }
        }
        let now = cx.now.now_ms();
        let content_type = text(argument, "contentType")
            .filter(|held| !held.is_empty())
            .map(str::to_owned);
        let written = cx.store.file().write(
            stage.stage,
            storage::FileStoreInput {
                storage_id,
                content_type,
                sha256: text(argument, "sha256").map(str::to_owned),
                created_time: now,
                updated_time: now,
            },
        );
        let written = match written {
            Ok(written) => written,
            Err(error) => {
                cx.store.stage().discard(stage.stage);
                return Err(authored(error));
            }
        };
        out.commits.push(Commit::effect(
            WatchChange {
                tables: ["_pending_uploads", "_id_mappings"]
                    .map(str::to_owned)
                    .to_vec(),
                rows: vec![system_row("_storage", written.storage_id.clone())],
            },
            false,
        ));
        Ok(Value::String(written.storage_id))
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn get_effect(cx: &mut Context<'_>, argument: &Value) -> Result<Value, Fault> {
        match Self::stored_file(cx, argument)? {
            Some(metadata) => session::file_blob(cx.store, &metadata),
            None => Ok(Value::Null),
        }
    }

    /// docs/spec/runtime/dispatch.yaml, Fetched
    fn chunk_effect(cx: &mut Context<'_>, argument: &Value) -> Result<Value, Fault> {
        let index = session::chunk_index(argument)?;
        match Self::stored_file(cx, argument)? {
            Some(metadata) => session::file_chunk(cx.store, &metadata, index),
            None => Ok(Value::Null),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Awaited
    fn stored_file(
        cx: &mut Context<'_>,
        argument: &Value,
    ) -> Result<Option<storage::FileMetadata>, Fault> {
        let named = text(argument, "storageId").unwrap_or("");
        let local = match value::RowId::decode(named) {
            Some(id) => cx
                .store
                .id()
                .resolve("_storage", id)
                .map_err(authored)?
                .into_id(),
            None => named.to_owned(),
        };
        let metadata = cx.store.file().read(&local).map_err(authored)?;
        if metadata.as_ref().is_some_and(storage::FileMetadata::held) {
            return Ok(metadata);
        }
        // docs/spec/files/reads.yaml, Uninstalled
        if gone(cx.store, value::RowId::decode(&local))? {
            return Ok(None);
        }
        Err(session::pending_file(named))
    }
}

/// docs/spec/fields/sealed.yaml, Call
type Argued = FxHashMap<u32, (Value, (String, String))>;

/// docs/spec/fields/sealed.yaml, Call, Image
type Written<'a> = (
    &'a String,
    &'a String,
    &'a String,
    Value,
    u32,
    Option<(String, String)>,
);
