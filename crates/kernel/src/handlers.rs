//! The application's functions, run in the core: QuickJS-ng holds the pack's modules warm, and
//! every handler's reads and writes are answered here, in process, from the store
//! (docs/spec/runtime/handlers.yaml, Owned, Action).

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
mod meter;

/// `meter_predicted` in `lib.rs`.
#[cfg(feature = "counters")]
pub(crate) fn meter_predicted() -> Result<crate::Predicted, storage::StorageError> {
    meter::Meter::predicted()
}

/// `meter_fielded` in `lib.rs`.
#[cfg(feature = "counters")]
pub(crate) fn meter_fielded(
    rows: usize,
    size: usize,
    held: bool,
) -> Result<[u64; 4], storage::StorageError> {
    meter::Meter::fielded(rows, size, held)
}

/// `meter_nested` in `lib.rs`.
#[cfg(feature = "counters")]
pub(crate) fn meter_nested(
    calls: usize,
    size: usize,
    context: usize,
) -> Result<u64, storage::StorageError> {
    meter::Meter::nesting(calls, size, context)
}

/// `meter_inserted` in `lib.rs`.
#[cfg(feature = "counters")]
pub(crate) fn meter_inserted(rows: usize, size: usize) -> Result<[u64; 4], storage::StorageError> {
    meter::Meter::inserting(rows, size)
}

/// `meter_bound` in `lib.rs`.
#[cfg(feature = "counters")]
pub(crate) fn meter_bound(ids: usize, step: u64) -> Result<[u64; 3], storage::StorageError> {
    meter::Meter::binding(ids, step)
}
mod nest;
mod query;
pub(crate) mod registry;
mod revision;
pub(crate) mod rows;
mod session;
mod sleepers;
mod state;
pub(crate) mod tracker;

use std::collections::VecDeque;

use binding::{Failure, RemoteOptions, WatchChange, WatchedDoc};
use runtime::{Kind, Now, Run, RunId};
use rustc_hash::FxHashMap;
use storage::{
    EmbeddedStore, JobCompletion, MutationStatus, RowChangeOp, RunEffects, RunFinish, RunPush,
    RunRoom, RunStart, RunWrite, ScheduledFunctionKind, StorageError,
};
use value::{Entropy, Hex, Limits, Object, Time, Value};

use crate::files::Urls;

use self::ids::Ids;
pub(crate) use self::query::{key_of, stood};
pub(crate) use self::registry::SealedArg;
use self::registry::{Declared, Function, Placement, Registry, canonical};
use self::session::{Env, Fault, Requested, Session, fault, thrown_name, typed};
use self::sleepers::Sleepers;
use self::state::{Finished, Grant, Replay, State};
pub(crate) use self::tracker::{Paged, ReadSet};

pub(crate) use self::state::Pins;

/// Convex's refusal of a call naming no function (`crates/udf/src/validation.rs`,
/// `missing_or_internal_error`).
#[cold]
#[optimize(size)]
#[inline(never)]
pub(crate) fn missing(name: &str) -> Fault {
    fault(
        "EMBEDDED_INVALID_ARGUMENT",
        &format!("Could not find public function for '{}'.", canonical(name)),
    )
}

/// A replicated mutation's push: the function it names and the runtime it runs under. Its
/// mutation id is the seed its runs draw from.
pub(crate) struct Push {
    pub(crate) function: String,
    pub(crate) schema_hash: String,
    pub(crate) module_graph_hash: String,
}

/// What a call asks of the function it names, beside its arguments.
#[derive(Default)]
pub(crate) struct Options {
    /// The call may name an internal function: it is the runtime's own.
    pub(crate) internal: bool,
    pub(crate) replay: Option<storage::RunCall>,
    /// The id a replicated mutation's push carries, and what it names.
    pub(crate) push: Option<(String, Push)>,
    /// The scheduled job the call is: its commit completes the job.
    pub(crate) job: Option<String>,
    pub(crate) pins: Pins,
    /// The token the run's identity was admitted with.
    pub(crate) token: Option<String>,
    /// The partition and identity the call was granted in.
    pub(crate) partition: String,
    pub(crate) identity: Option<Value>,
    /// docs/spec/fields/base.yaml, Device: the landing of the last transition the calling client
    /// applied.
    pub(crate) handed: Option<u64>,
}

pub(crate) struct Call<'a> {
    pub(crate) name: &'a str,
    pub(crate) kind: Kind,
    pub(crate) args: &'a [u8],
    pub(crate) options: Options,
}

/// What the core hands a run: the store, the upload URLs it mints, and the host's time.
pub(crate) struct Context<'a> {
    pub(crate) store: &'a EmbeddedStore,
    pub(crate) urls: &'a mut Urls,
    pub(crate) now: Time,
    /// The partition the store stands in now.
    pub(crate) standing: &'a str,
    /// docs/spec/fields/sealed.yaml, Call: the keys a call's sealed arguments are sealed under,
    /// and the sealing stream.
    pub(crate) sealer: &'a mut crate::sealer::Sealer,
    pub(crate) sealing: &'a mut seal::Entropy,
    /// docs/spec/sync/peers.yaml, Effects: the rooms a run's commit frames its record in.
    pub(crate) rooms: &'a mut crate::rooms::Rooms,
}

/// What a run read, which a watch matches commits against.
#[derive(Clone)]
#[expect(
    clippy::struct_excessive_bools,
    reason = "each is an independent fact one run reports, not a state"
)]
pub(crate) struct Reads {
    pub(crate) set: ReadSet,
    pub(crate) pages: Vec<Paged>,
    pub(crate) waiting: bool,
    /// The run returned after catching a refusal of a collaborative field the device does not hold
    /// (docs/spec/fields/disclosure.yaml, Manifest).
    pub(crate) unreached: bool,
    /// docs/spec/queries/watches.yaml, Unreturned
    pub(crate) unreturned: bool,
    /// docs/spec/fields/sealed.yaml, Served
    pub(crate) opened: bool,
    pub(crate) foreign: bool,
    pub(crate) misses: Vec<String>,
}

impl Reads {
    pub(crate) fn empty() -> Self {
        Self {
            set: ReadSet::empty(),
            pages: Vec::new(),
            waiting: false,
            unreached: false,
            unreturned: false,
            opened: false,
            foreign: false,
            misses: Vec::new(),
        }
    }

    /// docs/spec/queries/pagination.yaml, Unpinned
    pub(crate) fn unpinned(&self) -> bool {
        self.pages.iter().any(|read| !read.pinned)
    }
}

/// How a call ended.
pub(crate) enum Done {
    Returned(Vec<u8>),
    /// What the handler threw.
    Threw(Fault),
    /// A refusal in the lexicon's words, as [`fault`] marks it.
    Failed(Fault),
}

pub(crate) struct Ran {
    pub(crate) done: Done,
    pub(crate) reads: Option<Reads>,
    pub(crate) commit: Option<Commit>,
    /// What `done` returned, when the run already decoded it: a caller that needs the value takes
    /// it rather than decoding the bytes again.
    pub(crate) value: Option<Value>,
    /// A mutation refused `EMBEDDED_UNHELD` on a field a held page disclosed that the
    /// device has not reached yet, or on a sealed argument whose keys are still to be answered: it
    /// committed and recorded nothing, and while the deployment is reachable it runs again once
    /// the field lands or the answer moves (docs/spec/fields/disclosure.yaml, Unlanded;
    /// docs/spec/fields/sealed.yaml, Unkeyed).
    pub(crate) loading: bool,
    /// A mutation whose arguments name a hosted row the store does not hold: it ran nothing, and
    /// online the deployment decides it (docs/spec/mutations/online.yaml, Unheld).
    pub(crate) unheld: bool,
    /// [`crate::handlers::state::State::members`]: the deployment never decides the call.
    pub(crate) members: bool,
}

/// A call's arguments refused before its handler ran.
struct Refused {
    fault: Fault,
    /// [`Ran::unheld`].
    unheld: bool,
    /// [`Ran::loading`]: a sealed argument waits for an answer (docs/spec/fields/sealed.yaml,
    /// Unkeyed).
    loading: bool,
}

impl From<Fault> for Refused {
    fn from(fault: Fault) -> Self {
        Self {
            fault,
            unheld: false,
            loading: false,
        }
    }
}

impl From<crate::sealer::Unsealed> for Refused {
    fn from(unsealed: crate::sealer::Unsealed) -> Self {
        Self {
            fault: unsealed.failure,
            unheld: false,
            loading: unsealed.loading,
        }
    }
}

/// What a mutation's commit changed.
pub(crate) struct Commit {
    pub(crate) change: WatchChange,
    pub(crate) scheduled: bool,
    pub(crate) pushed: Option<String>,
    /// [`crate::handlers::state::State::removed`].
    pub(crate) removed: Vec<(String, Value)>,
    /// [`crate::handlers::state::State::moved`].
    pub(crate) moved: Vec<(String, String, Value)>,
    /// docs/spec/sync/peers.yaml, Released, Ranked
    pub(crate) rendered: remote::link::room::Moved,
}

impl Ran {
    fn threw(failure: Fault, members: bool) -> Self {
        Self {
            members,
            ..Self::done(Done::Threw(failure))
        }
    }

    const fn done(done: Done) -> Self {
        Self {
            done,
            reads: None,
            commit: None,
            value: None,
            loading: false,
            unheld: false,
            members: false,
        }
    }

    fn failed(failure: Fault) -> Self {
        Self::done(Done::Failed(failure))
    }

    /// A call made before the application's pack was installed.
    pub(crate) fn unready() -> Self {
        Self::failed(fault(
            "EMBEDDED_INVARIANT",
            "the application's pack is not installed",
        ))
    }
}

/// A `fetch` an action awaits, which the host performs.
pub(crate) struct Wait {
    pub(crate) run: u64,
    pub(crate) effect: u64,
    pub(crate) request: Value,
}

pub(crate) struct Settled {
    pub(crate) call: u32,
    pub(crate) ran: Ran,
}

#[derive(Default)]
pub(crate) struct Advanced {
    pub(crate) settled: Vec<Settled>,
    pub(crate) waits: Vec<Wait>,
    /// What the mutations an action ran changed, which no call's answer waits for.
    pub(crate) commits: Vec<Commit>,
}

/// An action awaiting effects.
struct Active {
    call: u32,
    state: State,
}

/// The application's engine: made by the first run, from the pack its install verified
/// (docs/spec/runtime/handlers.yaml, Touched).
enum Script {
    /// Installed and verified, with the seed every module's top level will draw from.
    Placed {
        root: Root,
        seed: [u8; 16],
    },
    Open(runtime::Engine),
    /// The engine the pack would make refused to open: every run is refused alike.
    Refused(Failure),
}

impl Script {
    /// The engine, made at `now` if no run made it yet.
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
    /// The actions asleep, by effect, and the wall-clock time each wakes at.
    sleeping: Sleepers,
    /// The names of the port operations' arguments, which every run's operations decode with.
    names: value::Names,
}

/// Where the application's installed pack lies: its manifest, a path natively and the name the
/// worker placed it under in a browser, and the ICU data file a host maps as its `icu` section in
/// place of a copy beside the manifest (the package's own, on Node and Bun); and the public key
/// the application's build wrote into its code, which every pack it installs is signed with, none
/// for an application built without one (docs/spec/runtime/pack/signature.yaml, Unsigned).
#[derive(Clone)]
pub(crate) struct Root {
    pub(crate) manifest: String,
    #[cfg_attr(
        target_arch = "wasm32",
        expect(dead_code, reason = "a browser's worker places ICU's section in OPFS")
    )]
    pub(crate) icu: Option<String>,
    pub(crate) key: Option<pack::Key>,
    /// The directory the files behind local file URLs are written in, none where the host mints
    /// them.
    pub(crate) cache: Option<String>,
}

impl Root {
    /// # Errors
    /// `EMBEDDED_DEFINITION` for a key that is not 64 lowercase hexadecimal digits.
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

/// The installed pack `root` names, its manifest verified under the application's key before
/// anything reads the pack.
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

/// The application's pack placed on the device: its manifest's path, which `CoreInput::Install`
/// names, the hashes the manifest records, and its store's schema as the binding encodes it.
#[cfg(unix)]
pub struct Placed {
    pub root: String,
    pub graph: String,
    pub schema: String,
    pub store: Vec<u8>,
}

/// Places the application's pack `origin` holds in the directory `dir` (`pack::Install`), each
/// section verified once, before it takes its digest's name.
///
/// # Errors
/// The pack's own refusal: `EMBEDDED_INVARIANT` for a pack that is incomplete, of another engine
/// or not what its manifest names, `EMBEDDED_STORAGE` for a directory that refused a write.
#[cfg(unix)]
pub fn place(origin: &dyn pack::Origin, dir: &str) -> Result<Placed, Failure> {
    let install = pack::Install::open(dir).map_err(|error| refused(&error))?;
    install
        .place(origin, &runtime::ENGINE)
        .map_err(|error| refused(&error))?;
    mapped(&install.root().to_string_lossy())
}

/// The application's pack whose manifest is `root`, where the build put it: a directory of the
/// application's bundle, or one inside its Android package (`pack::INSIDE`), mapped there and
/// never copied (docs/spec/runtime/pack/place.yaml, Placed).
///
/// # Errors
/// The pack's own refusal: `EMBEDDED_INVARIANT` for a pack that is incomplete, of another engine,
/// or stored compressed in a package.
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

/// The `app` section's item the packer writes the store's encoded schema to.
const STORE_SCHEMA: &str = "app/schema";

/// Opens the engine of the pack at `root` once at `now` and drops it, unless `opened` names that
/// pack, so a pack whose engine refuses to open is refused by its install
/// (docs/spec/runtime/handlers.yaml, Touched): the digest of the pack whose engine opened.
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
    let now = Now {
        wall_ms: now.wall_ms(),
        mono_ms: now.mono_ms(),
    };
    runtime::Engine::open(pack, now, [0; 16]).map_err(|error| definition(&error.to_string()))?;
    Ok(Some(digest))
}

/// The schema the installed pack at `root` holds as the packer wrote it, with what the store's
/// own omits: its sealed and membership fields (docs/spec/fields/sealed.yaml, Call); `None` for a
/// pack whose application declares no table, which carries it empty.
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

/// The state a seeded `Math.random` starts from, as the deployment's `seedEntropy` derives it
/// from a replicated mutation's seed.
fn seed_of(seed: &str) -> [u8; 16] {
    let mut state: u32 = 2_166_136_261;
    for unit in seed.encode_utf16() {
        state = (state ^ u32::from(unit)).wrapping_mul(16_777_619);
    }
    let mut out = [0u8; 16];
    out[..4].copy_from_slice(&state.to_le_bytes());
    out
}

fn prefix(entropy: &mut Entropy) -> u64 {
    let draw = entropy.read();
    u64::from_le_bytes([
        draw[0], draw[1], draw[2], draw[3], draw[4], draw[5], draw[6], draw[7],
    ])
}

/// Holds a run that pushes a record to its replay, by whether the store's pushes name an epoch and
/// whether the deployment answered a record of its replica
/// (docs/spec/runtime/limits/transactions.yaml, Replay), and the counted contexts of the record's
/// own module, of the component's `fields`, of the push endpoint's module, of the component's
/// `chunks` and of the push's settle module.
#[inline(never)]
fn replays(
    store: &EmbeddedStore,
    state: &mut State,
    args: &Value,
    contexts: [usize; 5],
) -> Result<(), storage::StorageError> {
    if state.replay.is_none() {
        return Ok(());
    }
    let held = meter::Held {
        epoch: matches!(store.deployment().epoch()?, Some(storage::Epoch::Named(_))),
        answered: store.fields().acked()?.is_some(),
    };
    state.meter.replays(args, held, contexts)
}

/// A thrown failure in the shape the store records it, which the deployment's replay reads.
/// Whether `failure` is `EMBEDDED_UNHELD` raised while the run met a field a held page
/// disclosed that the device has not reached: the store's count of such reads moved from `loads`.
fn loading(store: &EmbeddedStore, loads: u64, failure: &Failure) -> bool {
    failure.code.as_deref() == Some("EMBEDDED_UNHELD") && store.fields().loads() != loads
}

fn record(failure: &Failure) -> String {
    let mut out = String::new();
    if let Some(data) = &failure.data {
        out.push_str("{\"data\":");
        storage::json::write(data, &mut out);
        out.push_str(",\"kind\":\"convex\"}");
        return out;
    }
    out.push('{');
    if let Some(code) = &failure.code {
        out.push_str("\"code\":");
        storage::json::write_text(code, &mut out);
        out.push(',');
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

fn exceeded(message: &str) -> Fault {
    typed(StorageError::Exceeded(message.to_owned()))
}

/// A size as `humansize`'s `BINARY` writes it, as `Limit.result` in `lib/limit.ts` does.
#[cold]
#[optimize(size)]
#[inline(never)]
fn sized(size: usize) -> String {
    const UNITS: [&str; 5] = ["B", "KiB", "MiB", "GiB", "TiB"];
    let mut unit = 0;
    let mut divisor = 1_usize;
    while unit + 1 < UNITS.len() && size / divisor >= 1024 {
        divisor <<= 10;
        unit += 1;
    }
    if unit == 0 {
        return format!("{size} B");
    }
    let hundredths = (size * 100 + divisor / 2) / divisor;
    let (whole, part) = (hundredths / 100, hundredths % 100);
    match part {
        0 => format!("{whole} {}", UNITS[unit]),
        _ if part % 10 == 0 => format!("{whole}.{} {}", part / 10, UNITS[unit]),
        _ => format!("{whole}.{part:02} {}", UNITS[unit]),
    }
}

fn reads_of(state: &mut State, unreached: bool) -> Reads {
    let tracker = std::mem::take(&mut state.tracker);
    let (waiting, foreign, unreturned) = (tracker.waiting, tracker.foreign, tracker.unreturned);
    let opened = tracker.opened;
    let (set, pages, misses) = tracker.wire();
    Reads {
        set,
        pages,
        waiting,
        unreached,
        unreturned,
        opened,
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

impl Handlers {
    /// The application's functions the installed pack rooted at `root` holds, verified: its
    /// engine is made by their first run.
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
        let ids = Ids::new(prefix(entropy));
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

    /// The hashes of the schema and the module graph a replicated mutation's push names.
    pub(crate) fn hashes(&self) -> (&str, &str) {
        (&self.schema_hash, &self.module_graph_hash)
    }

    /// docs/spec/runtime/handlers.yaml, Skew
    pub(crate) fn skew(&self, options: &RemoteOptions) -> Result<(), Failure> {
        skewed(&self.schema_hash, &self.module_graph_hash, options)
    }

    /// The push a call of `name` carries when it names a replicated mutation: the core mints its
    /// id, which is also the seed its runs draw from, as it takes the call.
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

    /// Whether `name` is a deployment's function the pack names, which the device never runs.
    pub(crate) fn hosted(&self, name: &str) -> bool {
        self.registry.hosted(canonical(name)).is_some()
    }

    /// docs/spec/sync/hosted.yaml, Unnamed
    pub(crate) fn absent(&self, name: &str) -> bool {
        let name = canonical(name);
        self.registry.get(name).is_none() && self.registry.hosted(name).is_none()
    }

    /// Whether `name` is a replicated mutation, which the deployment also runs as a client's call
    /// of it.
    pub(crate) fn replicated(&self, name: &str) -> bool {
        self.registry.get(canonical(name)).is_some_and(|function| {
            function.kind == Kind::Mutation && function.placement == Placement::Replicated
        })
    }

    /// Whether the call of `name` with `args` carries a sealed argument, whose plaintext only the
    /// device's own run may see (docs/spec/fields/sealed.yaml, Unkeyed): an optional sealed
    /// argument the call leaves out carries none. Arguments that do not decode as an object are
    /// taken as carrying one.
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

    pub(crate) fn local(&self, name: &str) -> bool {
        self.registry
            .get(canonical(name))
            .is_some_and(|function| function.placement == Placement::Local)
    }

    /// The store moved to another identity partition: the ids it mints are minted afresh.
    pub(crate) fn moved(&mut self) {
        let prefix = prefix(&mut self.entropy);
        self.ids.renew(prefix);
    }

    /// The earliest wall-clock time an action asleep wakes at.
    pub(crate) fn wake(&self) -> Option<f64> {
        self.sleeping.wake()
    }

    /// Returns the spans the engine's region holds nothing in.
    pub(crate) fn release(&self) {
        if let Some(engine) = self.script.engine() {
            engine.release();
        }
    }

    /// What the engine's region maps and lends, for the bench's memory floor.
    #[cfg(feature = "counters")]
    pub(crate) fn held(&self) -> value::region::Held {
        self.script.engine().map_or_default(runtime::Engine::held)
    }

    /// What the engine's runtime holds, for the bench's memory floor.
    #[cfg(feature = "counters")]
    pub(crate) fn memory(&self) -> runtime::Memory {
        self.script.engine().map_or_default(runtime::Engine::memory)
    }

    /// The sleeping entries the engine has examined, for the scale gates.
    #[cfg(feature = "counters")]
    pub(crate) fn visits(&self) -> u64 {
        self.sleeping.visits()
    }

    fn request_id(&mut self) -> String {
        Hex::encode(&self.entropy.read()[..8])
    }

    /// Refuses a call of the wrong kind, or of an internal function from outside.
    fn callable(name: &str, function: &Function, call: &Call<'_>) -> Result<(), Fault> {
        let local = function.placement == Placement::Local;
        let kind = |kind: Kind| match kind {
            Kind::Query => "query",
            Kind::Mutation => "mutation",
            Kind::Action => "action",
        };
        if function.kind != call.kind {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                &if local {
                    format!(
                        "{name} is a local {} and cannot be called as a {}.",
                        kind(function.kind),
                        kind(call.kind)
                    )
                } else {
                    format!("{name} is not a {}", kind(call.kind))
                },
            ));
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

    /// The arguments as the handler receives them: a Convex object whose hosted ids of rows this
    /// device inserted under the ids it minted are swapped for those, held to the declared
    /// validator.
    fn arguments(
        cx: &mut Context<'_>,
        seals: bool,
        replicated: bool,
        declared: &Declared,
        call: &Call<'_>,
        given: Option<Value>,
    ) -> Result<(Value, Vec<u8>), Refused> {
        let store = cx.store;
        let mut args = match given {
            Some(args) => args,
            None => Value::decode(call.args).map_err(|_| {
                fault(
                    "EMBEDDED_INVALID_ARGUMENT",
                    "The arguments to a Convex function must be an object.",
                )
            })?,
        };
        if !matches!(args, Value::Object(_)) {
            return Err(fault(
                "EMBEDDED_INVALID_ARGUMENT",
                "The arguments to a Convex function must be an object.",
            )
            .into());
        }
        ids::filed(store, &mut args).map_err(typed)?;
        if let Some(walk) = &declared.walk {
            let query = call.kind == Kind::Query;
            let mut unmapped = None;
            let mut bind = |tables: &[String], id: &str| -> Result<Option<String>, StorageError> {
                let Some(row @ value::RowId::Hosted { .. }) = value::RowId::decode(id) else {
                    return Ok(None);
                };
                for table in tables {
                    match store.id().resolve(table, row)? {
                        storage::Locus::Unbound { .. } => {}
                        filing => {
                            return Ok(Some(filing.into_id()).filter(|local| local != id));
                        }
                    }
                }
                if !query {
                    unmapped.get_or_insert_with(|| tables.join(" or "));
                }
                Ok(None)
            };
            walk.rewrite(&mut args, &mut bind).map_err(typed)?;
            if let Some(tables) = unmapped {
                let shown = format!(
                    "mutation argument references a hosted {tables} id that is not disclosed locally"
                );
                return Err(Refused {
                    fault: typed(StorageError::Unheld(shown)),
                    unheld: true,
                    loading: false,
                });
            }
        }
        // A scheduled job and the runtime's own call carry the envelopes the original call
        // sealed; an action's `runMutation` records a push of its own, its arguments the action's
        // plaintext; a call a worker makes under its receipt carries its page's plaintext, carried
        // to a new term or not (docs/spec/fields/sealed.yaml, Call).
        let original =
            call.options.job.is_none() && (!call.options.internal || call.options.push.is_some());
        let refused = |failure: Failure| Refused::from(Box::new(failure));
        if seals && original && !declared.sealed.is_empty() {
            cx.sealer
                .seal(store, cx.sealing, &declared.sealed, &mut args)
                .map_err(Refused::from)?;
        }
        if seals && original && replicated && call.kind == Kind::Mutation && cx.sealer.filing() {
            let sealed: Vec<&str> = declared
                .sealed
                .iter()
                .map(|arg| arg.name.as_str())
                .collect();
            cx.sealer.name(store, &sealed, &args).map_err(refused)?;
        }
        if let Some(validator) = &declared.args
            && let Some(refusal) = validator.refusal(&args, "args", &|table| {
                store.id().hosted().number(table).ok().flatten()
            })
        {
            return Err(fault("EMBEDDED_INVALID_ARGUMENT", &refusal).into());
        }
        let bytes = args.encode();
        Ok((args, bytes))
    }

    /// Starts a call. A query or a mutation answers at once; an action answers once it ends,
    /// and until then names what it awaits. `given` is its arguments already decoded, which the
    /// run takes rather than decoding them again.
    pub(crate) fn call(
        &mut self,
        cx: &mut Context<'_>,
        id: u32,
        call: &Call<'_>,
        given: Option<Value>,
    ) -> Advanced {
        let mut out = Advanced::default();
        if call.kind == Kind::Action {
            self.start_action(cx, id, call, &mut out);
        } else {
            let ran = self.sync(cx, call, given);
            out.settled.push(Settled { call: id, ran });
        }
        out
    }

    /// Runs a query or a mutation to its end.
    #[expect(
        clippy::unused_result_ok,
        reason = "the run failed with its own error, which the call is answered with"
    )]
    fn sync(&mut self, cx: &mut Context<'_>, call: &Call<'_>, given: Option<Value>) -> Ran {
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
            Err(error) => return Ran::failed(typed(error)),
        };
        let replicated = placement != Placement::Local;
        let (args, bytes) = match Self::arguments(cx, true, replicated, declared, call, given) {
            Ok(args) => args,
            Err(refused) => {
                return Ran {
                    unheld: refused.unheld,
                    loading: refused.loading,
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
        let merged = declared.merged.clone();
        self.next += 1;
        let request = self.request_id();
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
        let mut time = cx.now.wall_ms();
        if call.kind == Kind::Mutation {
            let given = (&args, merged.as_slice(), paths.as_slice());
            match Self::start(cx.store, &mut state, call, given, placement) {
                Ok(Started::Run(started)) => {
                    time = started;
                    if placement != Placement::Local {
                        state.replay = call.options.push.as_ref().map(|(mutation_id, _)| Replay {
                            created_at: started,
                            mutation_id: mutation_id.clone(),
                            checkpoints: Vec::new(),
                            files: Vec::new(),
                        });
                        if let Err(error) = replays(cx.store, &mut state, &args, contexts) {
                            return Ran::failed(typed(error));
                        }
                    }
                }
                Ok(Started::Answered(done)) => return Ran::done(done),
                Err(message) => return Ran::failed(message),
            }
        }
        let seed = match (&call.options.push, call.kind) {
            (Some((mutation_id, _)), Kind::Mutation) if placement != Placement::Local => {
                time = time.trunc();
                seed_of(mutation_id)
            }
            _ => {
                let mut seed = [0u8; 16];
                seed.copy_from_slice(&self.entropy.read()[..16]);
                seed
            }
        };
        let loads = cx.store.fields().loads();
        let met = cx.store.fields().met();
        let executed = self.execute(cx, &mut state, &name, call.kind, &bytes, (seed, time));
        if let Err(message) = executed {
            if call.kind == Kind::Mutation {
                cx.store.run().finish(RunFinish::Threw).ok();
            }
            let loading = loading(cx.store, loads, &message);
            return Ran {
                loading,
                ..Ran::failed(message)
            };
        }
        if call.kind == Kind::Mutation {
            self.finish_mutation(cx, state, &name, call, loads)
        } else {
            self.finish_query(cx.store, state, &name, met)
        }
    }

    /// Opens a mutation's run in the store, answering a replay it already settled.
    #[inline(never)]
    fn start(
        store: &EmbeddedStore,
        state: &mut State,
        call: &Call<'_>,
        (args, merged, paths): (&Value, &[(String, String)], &[String]),
        placement: Placement,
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
                    mutation_id: mutation_id.clone(),
                    function: push.function.clone(),
                    id_paths: paths.to_vec(),
                    schema_hash: push.schema_hash.clone(),
                    module_graph_hash: push.module_graph_hash.clone(),
                    handed: call.options.handed,
                    declared: merged.to_vec(),
                }),
            })
            .map_err(typed)?;
        if let Some(mut receipt) = started.receipt {
            if let Some(result) = &mut receipt.result {
                ids::filed(store, result).map_err(typed)?;
            }
            return Ok(Started::Answered(answered(receipt)));
        }
        state.mutating();
        Ok(Started::Run(started.time))
    }

    /// Runs `name`'s handler in the engine until it settles or awaits an effect: what it awaits
    /// is answered.
    fn execute(
        &mut self,
        cx: &mut Context<'_>,
        state: &mut State,
        name: &str,
        kind: Kind,
        args: &[u8],
        (seed, time): ([u8; 16], f64),
    ) -> Result<Vec<Requested>, Fault> {
        let Self {
            script,
            registry,
            ids,
            entropy,
            names,
            ..
        } = self;
        names.keep();
        let engine = script.open(Now {
            wall_ms: cx.now.wall_ms(),
            mono_ms: cx.now.mono_ms(),
        })?;
        let mut env = Env {
            store: cx.store,
            registry,
            ids,
            urls: cx.urls,
            entropy,
            now: cx.now,
            sealer: cx.sealer,
            sealing: cx.sealing,
            names,
        };
        let mut session = Session::new(&mut env, state);
        let run = Run {
            id: session_run(&session),
            function: name,
            kind,
            args,
            seed,
            now: Now {
                wall_ms: time,
                mono_ms: cx.now.mono_ms(),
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
        store: &EmbeddedStore,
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
            loading: false,
            unheld: false,
            members: false,
        }
    }

    /// What a function returned, held to its declared validator and, when `limited`, Convex's size
    /// bound, with the value it decoded to meet the validator, if it did.
    fn returned(
        &self,
        store: &EmbeddedStore,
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

    /// Holds `bytes` as [`Self::returned`] does, answering the value it decoded to meet the
    /// declared validator, if it did.
    fn checked(
        &self,
        store: &EmbeddedStore,
        name: &str,
        bytes: &[u8],
        allow_pending: bool,
        limited: bool,
    ) -> Result<Option<Value>, Done> {
        let invariant = || {
            Done::Failed(fault(
                "EMBEDDED_INVARIANT",
                "the handler returned bytes that are not a value",
            ))
        };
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
            let Ok(value) = Value::decode(bytes) else {
                return Err(invariant());
            };
            if let Some(refusal) = validator.refusal(&value, "return value", &|table| {
                store.id().hosted().number(table).ok().flatten()
            }) {
                return Err(Done::Failed(fault("EMBEDDED_INVALID_ARGUMENT", &refusal)));
            }
            decoded = Some(value);
        }
        if limited && bytes.len() > Limits::FUNCTION_RESULT_BYTES {
            return Err(Done::Failed(exceeded(&format!(
                "Function {name} return value is too large (actual: {}, limit: {})",
                sized(bytes.len()),
                sized(Limits::FUNCTION_RESULT_BYTES),
            ))));
        }
        Ok(decoded)
    }

    /// docs/spec/sync/peers.yaml, Departed: each sealed field of a row the pushed run moved to another
    /// audience, from the one it met the row in to the one it left it in, sealed again to the
    /// destination and staged over the envelope the run met once its handler returned, as the
    /// deployment swaps it in after its replay.
    #[inline(never)]
    fn swapped(
        cx: &mut Context<'_>,
        state: &mut State,
    ) -> Result<Vec<storage::Swap>, crate::sealer::Unsealed> {
        let audienced = std::mem::take(&mut state.audienced);
        if state.replay.is_none() || audienced.is_empty() {
            return Ok(Vec::new());
        }
        let staged = |error: StorageError| crate::sealer::Unsealed::from(*typed(error));
        let mut swaps = Vec::new();
        for (table, id, before, root) in audienced {
            let Some(row) = cx.store.run().read(&table, &id).map_err(staged)? else {
                continue;
            };
            let Ok(after) = Value::decode(&row.row) else {
                continue;
            };
            for (field, met, sealed) in cx
                .sealer
                .reseal(cx.store, cx.sealing, &table, &before, &after)?
            {
                let mut patch = Object::with_capacity(1);
                patch.insert(field.as_str(), Value::Bytes(sealed.clone()));
                cx.store
                    .run()
                    .write(
                        &RunWrite::Patch {
                            table: table.clone(),
                            id: id.clone(),
                            unset: Vec::new(),
                            time: None,
                            root,
                        },
                        RunRoom {
                            read: usize::MAX,
                            written: usize::MAX,
                        },
                        &Value::Object(patch).encode(),
                    )
                    .map_err(staged)?;
                swaps.push(storage::Swap {
                    table: table.clone(),
                    row: id.clone(),
                    field,
                    digest: value::Domain::VALUE.hash(&met),
                    envelope: sealed,
                });
            }
        }
        Ok(swaps)
    }

    /// Commits a mutation's run, or ends it: its rows, its schedules, and the push it queued.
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
        loads: u64,
    ) -> Ran {
        let recorded = call.options.replay.is_some();
        let finished = state.outcome();
        let failure = |cx: &Context<'_>| {
            cx.store.run().finish(RunFinish::Threw).ok();
        };
        let bytes = match finished {
            Some(Finished::Returned(_) | Finished::Threw(_)) if state.forwarded => {
                failure(cx);
                return Ran::threw(typed(StorageError::Unheld(name.to_owned())), state.members);
            }
            Some(Finished::Returned(bytes)) => bytes,
            Some(Finished::Threw(failed))
                if loading(cx.store, loads, &failed)
                    || state.keyed && failed.code.as_deref() == Some("EMBEDDED_UNHELD") =>
            {
                failure(cx);
                return Ran {
                    loading: true,
                    unheld: false,
                    ..Ran::done(Done::Threw(failed))
                };
            }
            Some(Finished::Threw(failed)) => {
                failure(cx);
                return Ran::threw(failed, state.members);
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
        let swaps = match Self::swapped(cx, &mut state) {
            Ok(swaps) => swaps,
            Err(unsealed) => {
                failure(cx);
                return Ran {
                    loading: unsealed.loading,
                    ..Ran::threw(unsealed.failure, state.members)
                };
            }
        };
        let now_ms = cx.now.now_ms();
        let (pushed, mut carried) = state.pushed();
        if let Some(carried) = carried.as_mut() {
            carried.swaps = swaps;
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
        let systems = system_rows(&effects);
        let commit_ts = pending(&value);
        let (store, rooms) = (cx.store, &mut *cx.rooms);
        let mut rendered = remote::link::room::Moved::default();
        let finished = store.run().projected(
            RunFinish::Returned {
                result: recorded.then(|| value.clone()),
                commit_ts,
                effects,
                changes: true,
            },
            &mut |event, mutation, written| {
                rendered.join(rooms.committed(event, (mutation, written))?);
                Ok(())
            },
        );
        let finished = match finished {
            Ok(finished) => finished,
            Err(error) => return Ran::failed(typed(error)),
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
        let mut change = watch_change(finished.changes, finished.changed_tables, systems);
        if let Err(error) = reranked(store, &mut change, std::mem::take(&mut rendered.rows)) {
            return Ran::failed(typed(error));
        }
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
            loading: false,
            unheld: false,
            members: false,
        }
    }
}

/// The change of row `id` of a system table, which no document image names.
pub(crate) fn system_row(table: &str, id: String) -> WatchedDoc {
    WatchedDoc {
        table: table.to_owned(),
        id,
        doc: None,
        fields: None,
    }
}

/// The rows of the system tables a run's effects write, each by its id.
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

/// What a commit changed, as the watches hear it (docs/spec/queries/watches.yaml, Rerun): the
/// rows of the system tables its effects wrote, `systems`, by id.
/// docs/spec/sync/peers.yaml, Ranked
fn reranked(
    store: &storage::EmbeddedStore,
    change: &mut WatchChange,
    ranked: Vec<(String, String)>,
) -> Result<(), storage::StorageError> {
    for (table, id) in ranked {
        let doc = store.doc().image(&table, &id)?;
        match change
            .rows
            .iter_mut()
            .find(|row| row.table == table && row.id == id)
        {
            Some(row) => row.doc = doc,
            None => change.rows.push(WatchedDoc {
                table,
                id,
                doc,
                fields: None,
            }),
        }
    }
    Ok(())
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

/// How a mutation's start answered.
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

/// docs/spec/runtime/tabs.yaml, Receipt.
pub(crate) fn answered(receipt: storage::MutationRecord) -> Done {
    match receipt.status {
        MutationStatus::Committed => Done::Returned(receipt.result.unwrap_or(Value::Null).encode()),
        MutationStatus::Failed => Done::Threw(Box::new(receipt.error.map_or_else(
            || Failure::plain(format!("mutation failed: {}", receipt.mutation_id)),
            |recorded| unrecorded(&recorded),
        ))),
        MutationStatus::Sent => Done::Failed(Box::new(crate::hosted::lost())),
    }
}

pub(crate) fn keep(
    store: &EmbeddedStore,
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

/// The failure a store's [`record`] text holds.
fn unrecorded(recorded: &str) -> Failure {
    let Ok(parsed) = serde_json::from_str::<serde_json::Value>(recorded) else {
        return Failure::plain(recorded);
    };
    let text = |name: &str| parsed.get(name)?.as_str().map(str::to_owned);
    if let Some(data) = parsed
        .get("data")
        .and_then(|data| storage::json::value(&data.to_string()).ok())
    {
        return Failure {
            data: Some(data),
            ..Failure::plain("")
        };
    }
    Failure {
        code: text("code"),
        refusal: text("refusal"),
        name: text("name").filter(|_| parsed.get("code").is_none()),
        ..Failure::plain(text("message").unwrap_or_else(|| recorded.to_owned()))
    }
}

/// What an effect the core performed is rejected with, as the handler awaiting it receives it.
pub(crate) struct Rejected(Fault);

impl From<Fault> for Rejected {
    fn from(failure: Fault) -> Self {
        Self(failure)
    }
}

/// How an effect performed in the core answers: its value now, or a wait for the host.
enum Performed {
    Now(Result<Value, Rejected>),
    Wait(Wait),
    /// The action's `setTimeout`, which `wake_due` resumes at its time.
    Asleep,
}

impl Handlers {
    /// Starts an action: its handler runs until it settles or awaits an effect.
    fn start_action(&mut self, cx: &mut Context<'_>, id: u32, call: &Call<'_>, out: &mut Advanced) {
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
                .and_then(|()| self.registry.declared(function).map_err(typed))
                .and_then(|declared| {
                    Self::arguments(cx, false, false, declared, call, None)
                        .map_err(|refused| refused.fault)
                })
                .map(|args| (args, function.placement)),
        };
        let ((_, bytes), placement) = match prepared {
            Ok(prepared) => prepared,
            Err(message) => {
                out.settled.push(Settled {
                    call: id,
                    ran: Ran::failed(message),
                });
                return;
            }
        };
        self.next += 1;
        let run = self.next;
        let request = self.request_id();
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
        match self.execute(cx, &mut state, &name, Kind::Action, &bytes, (seed, time)) {
            Err(message) => out.settled.push(Settled {
                call: id,
                ran: Ran::failed(message),
            }),
            Ok(requests) => {
                self.runs.insert(run, Active { call: id, state });
                self.drive(cx, run, requests, out);
            }
        }
    }

    /// Performs what an action awaits as far as the core can, and settles the action once it ends.
    fn drive(
        &mut self,
        cx: &mut Context<'_>,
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
                self.settle(cx.store, run, out);
                return;
            }
            let Some(request) = queue.pop_front() else {
                return;
            };
            match self.perform(cx, run, &request, out) {
                Performed::Wait(wait) => out.waits.push(wait),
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

    /// Ends an action the engine could not carry on.
    fn fail(&mut self, run: u64, failure: Fault, out: &mut Advanced) {
        if let Some(active) = self.runs.remove(&run) {
            out.settled.push(Settled {
                call: active.call,
                ran: Ran::failed(failure),
            });
        }
    }

    /// An action that ended: its answer.
    fn settle(&mut self, store: &EmbeddedStore, run: u64, out: &mut Advanced) {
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
                self.returned(store, &name, bytes, false, active.state.meter.limited())
                    .0
            }
            Some(Finished::Threw(failure)) => Done::Threw(failure),
            Some(Finished::Exceeded(message)) => Done::Failed(exceeded(&message)),
            None => Done::Failed(fault(
                "EMBEDDED_INVARIANT",
                "the action ended without an outcome",
            )),
        };
        out.settled.push(Settled {
            call: active.call,
            ran: Ran::done(done),
        });
    }

    /// Completes the effect `effect` of action `run` with `answer`, and runs the action on.
    fn resume(
        &mut self,
        cx: &mut Context<'_>,
        run: u64,
        effect: runtime::Effect,
        answer: &Result<Value, Rejected>,
    ) -> Result<Vec<Requested>, Fault> {
        let Some(mut active) = self.runs.remove(&run) else {
            return Ok(Vec::new());
        };
        let Self {
            script,
            registry,
            ids,
            entropy,
            names,
            ..
        } = self;
        names.keep();
        let now = Now {
            wall_ms: cx.now.wall_ms(),
            mono_ms: cx.now.mono_ms(),
        };
        let engine = script.open(now)?;
        let mut env = Env {
            store: cx.store,
            registry,
            ids,
            urls: cx.urls,
            entropy,
            now: cx.now,
            sealer: cx.sealer,
            sealing: cx.sealing,
            names,
        };
        let mut session = Session::new(&mut env, &mut active.state);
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
                        message: if data.is_some() {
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
        let requests = std::mem::take(&mut session.requests);
        self.runs.insert(run, active);
        Ok(requests)
    }

    /// An effect the host performed for an action: its answer.
    pub(crate) fn complete(
        &mut self,
        cx: &mut Context<'_>,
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

    /// The actions asleep whose time has passed wake.
    pub(crate) fn wake_due(&mut self, cx: &mut Context<'_>) -> Advanced {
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

    /// Whether an action is suspended.
    pub(crate) fn running(&self) -> bool {
        !self.runs.is_empty()
    }

    fn perform(
        &mut self,
        cx: &mut Context<'_>,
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
            2 => Performed::Now(self.call_effect(cx, run, argument, out)),
            3 => Performed::Now(
                self.schedule_effect(cx, run, argument, out)
                    .map_err(Rejected::from),
            ),
            4 => Performed::Now(Self::cancel_effect(cx, argument, out).map_err(Rejected::from)),
            5 => Performed::Now(self.store_effect(cx, argument, out).map_err(Rejected::from)),
            6 => Performed::Now(Self::get_effect(cx, argument).map_err(Rejected::from)),
            op => Performed::Now(Err(
                fault("EMBEDDED_INVARIANT", &format!("no effect {op}")).into()
            )),
        }
    }

    /// An action's `runQuery`, `runMutation` or `runAction`: a call of its own, as the identity
    /// and in the partition the action began in.
    fn call_effect(
        &mut self,
        cx: &mut Context<'_>,
        run: u64,
        argument: &Value,
        out: &mut Advanced,
    ) -> Result<Value, Rejected> {
        let Some(active) = self.runs.get(&run) else {
            return Ok(Value::Null);
        };
        if cx.standing != active.state.partition {
            return Err(fault(
                "EMBEDDED_RUNTIME",
                "The store moved to another identity partition while this work ran; it was not applied.",
            ).into());
        }
        let kind = match text(argument, "kind") {
            Some("mutation") => Kind::Mutation,
            Some("action") => Kind::Action,
            _ => Kind::Query,
        };
        let Some(named) = text(argument, "name") else {
            return Err(fault(
                "EMBEDDED_UNSUPPORTED",
                "Unsupported component function reference: a call names a function by its path.",
            )
            .into());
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
        let placement = self.registry.get(&name).map(|function| function.placement);
        let mut options = Options {
            internal: true,
            partition,
            identity,
            token,
            ..Options::default()
        };
        if kind == Kind::Mutation && placement == Some(Placement::Replicated) {
            let id = format!("action_{}", Hex::encode(&self.entropy.read()[..12]));
            options.push = Some((
                id,
                Push {
                    function: name.clone(),
                    schema_hash: self.schema_hash.clone(),
                    module_graph_hash: self.module_graph_hash.clone(),
                },
            ));
        }
        let call = Call {
            name: &name,
            kind,
            args: &args,
            options,
        };
        if kind == Kind::Action {
            return Err(fault(
                "EMBEDDED_UNSUPPORTED",
                "A device action does not run another action yet.",
            )
            .into());
        }
        let mut ran = self.sync(cx, &call, None);
        if let Some(commit) = ran.commit.take() {
            out.commits.push(commit);
        }
        let mut value = match ran.done {
            Done::Returned(bytes) => match ran.value {
                Some(value) => value,
                None => Value::decode(&bytes)
                    .map_err(|_| fault("EMBEDDED_INVARIANT", "a call answered no value"))?,
            },
            Done::Threw(failure) | Done::Failed(failure) => return Err(failure.into()),
        };
        cx.sealer
            .open(&mut value)
            .map_err(|failure| Rejected::from(Box::new(failure)))?;
        Ok(value)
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
        let job = storage::ScheduledJob {
            job_id: self.ids.fresh("_scheduled_functions"),
            kind,
            name: name.to_owned(),
            args: argument
                .get("args")
                .cloned()
                .unwrap_or_else(|| Value::Object(Object::new())),
            #[expect(clippy::cast_possible_truncation, reason = "a time in milliseconds")]
            due_time: (ts * 1000.0).trunc() as i64,
            state: storage::ScheduledState::Pending,
            created_time: now,
            updated_time: now,
            error: None,
        };
        cx.store.schedule().write(&job).map_err(typed)?;
        out.commits.push(Commit {
            change: WatchChange {
                tables: Vec::new(),
                rows: vec![system_row("_scheduled_jobs", job.job_id.clone())],
            },
            scheduled: true,
            pushed: None,
            removed: Vec::new(),
            moved: Vec::new(),
            rendered: remote::link::room::Moved::default(),
        });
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
            .map_err(typed)?;
        out.commits.push(Commit {
            change: WatchChange {
                tables: Vec::new(),
                rows: canceled
                    .into_iter()
                    .map(|job| system_row("_scheduled_jobs", job.job_id))
                    .collect(),
            },
            scheduled: true,
            pushed: None,
            removed: Vec::new(),
            moved: Vec::new(),
            rendered: remote::link::room::Moved::default(),
        });
        Ok(Value::Null)
    }

    /// An action's `ctx.storage.store`: the bytes staged and published as one file.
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
        let stage = cx.store.stage().open().map_err(typed)?;
        for piece in bytes.chunks(stage.chunk.max(1)) {
            if let Err(error) = cx.store.stage().append(stage.stage, piece) {
                cx.store.stage().discard(stage.stage);
                return Err(typed(error));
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
                source: None,
                sha256: text(argument, "sha256").map(str::to_owned),
                created_time: now,
                updated_time: now,
            },
        );
        let written = match written {
            Ok(written) => written,
            Err(error) => {
                cx.store.stage().discard(stage.stage);
                return Err(typed(error));
            }
        };
        out.commits.push(Commit {
            change: WatchChange {
                tables: ["_pending_uploads", "_id_mappings"]
                    .map(str::to_owned)
                    .to_vec(),
                rows: vec![system_row("_storage", written.storage_id.clone())],
            },
            scheduled: false,
            pushed: None,
            removed: Vec::new(),
            moved: Vec::new(),
            rendered: remote::link::room::Moved::default(),
        });
        Ok(Value::String(written.storage_id))
    }

    /// An action's `ctx.storage.get`: the file's bytes and type, or `null`.
    fn get_effect(cx: &mut Context<'_>, argument: &Value) -> Result<Value, Fault> {
        let named = text(argument, "storageId").unwrap_or("");
        let local = match value::RowId::decode(named) {
            Some(id) => cx
                .store
                .id()
                .resolve("_storage", id)
                .map_err(typed)?
                .into_id(),
            None => named.to_owned(),
        };
        let Some(metadata) = cx.store.file().read(&local).map_err(typed)? else {
            return Ok(Value::Null);
        };
        session::file_bytes(cx.store, &metadata)
    }
}
