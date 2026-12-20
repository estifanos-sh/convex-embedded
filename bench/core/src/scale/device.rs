//! `device <pack> [dir]`: the core's watch and hosted-call gates, each run at `n`
//! and `10n` over the bench application's pack, the core driven as a host drives it with a
//! deployment configured that never answers, so every row written stays unmapped. Each gate prints
//! one `gate` line, which `bench/run.ts --race scale` reads.
//!
//! - `pending watches`: `n` hosted watches of a query whose id argument names a row inserted
//!   offline, so none can form its subscription: a turn that moves nothing costs the allocations
//!   it did with one waiting (Principle 3: a wait ends on its event, the settlement that maps it).
//! - `pending actions`: `n` actions of the deployment's waiting for an id of theirs to map: a
//!   commit of a row none of them names costs the allocations it did with one waiting.
//! - `queued hosted calls`: `n` hosted mutations queued for a session and `n` hosted queries
//!   waiting to be sent on one: a commit of a row none names costs the allocations it did with one.
//! - `hosted calls through a tick`: `n` hosted queries held for an identity the store is not in and
//!   `n` hosted mutations with the running session: a tick of that session examines the entries
//!   it examined with one, since nothing a tick carries lets a held call go.
//! - `system get`: a point read of one of `n` scheduled jobs through `db.system.get` costs what it
//!   does with one job.
//! - `system take`: `db.system.query` of the jobs table, `take(1)`, costs what it does with one job.
//! - `system range`: `db.system.query` of the jobs table over a creation-time range at the
//!   table's far end, or before its start, from either end: each costs what it does with one job,
//!   the walk seeking to its range's near end and stopping at its far end.
//! - `search overlay`: a mutation's search stream over the rows it staged costs what it does with
//!   one chunk when it reads ten rows' chunks: the staged rows are encoded once a stream.
//! - `held actions`, `completions` (`runs.rs`): the effect entries the engine examines per query run
//!   and per completed effect while `n` actions each await an effect nothing answers.
//! - `sleeping actions`: the sleeping entries one idle exchange examines while `n` actions sleep.
//! - `query result decodes`: an action reading `n` rows through a nested query allocates what one
//!   decode of them does, the answer decoded once for the validator and handed on to the action.
//! - `uncovered watch`, `retained rerun decodes`: a hosted watch whose retained result holds `n`
//!   rows no row of it covers, played against a deployment the gate answers for, reruns as the
//!   device writes one of its rows: past the same rerun reading the store alone, it asks the store
//!   what it did at `n` rows, and allocates one decode of the rows and what it did at `n` past it.
//! - `unpaired reruns`, `unpaired walk` (`localized.rs`): a retained answer naming `n` hosted ids
//!   the device holds no row of runs again on none of their rows' landings under their own ids, so
//!   the ids it walks a landed row stay none (docs/spec/runtime/dispatch.yaml, Localized).
//! - `watch fan` (`fan_laws`): one query watched by `n` and `10n` subscribers: a commit that
//!   changes its answer runs it once and encodes the answer once, publishing it to every
//!   subscriber with the edits from the answer they hold.
//! - `watch scope stand-ins`, `watch scope while routing` (`fan_laws`): a subscriber asking for the
//!   deployment's copy that joins a query others watch from the store is handed loading, never
//!   the store's answer, until that copy lands; and one that joins while the install is underway
//!   opens the watch on the deployment's copy once it is routed.
//! - `watch scope departed` (`fan_laws`): a page's `n` hosted watches leave, never released, as
//!   its worker ends (docs/spec/runtime/tabs.yaml, Leave).
//! - `page read`: a point read of a row `n` bytes long allocates in proportion to `n`, the page the
//!   store reads it as decoded where it stands and not joined whole first.
//! - `sibling nested calls` (`siblings.rs`), `nested call arguments` (`carried.rs`).
//! - `R1`..`R6` (`reopen.rs`): the core's reopen of a store instance that ended under it.

use std::collections::BTreeMap;
use std::path::Path;
use std::process::ExitCode;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};

use binding::{CallKind, CallRequest, CoreAnswer, CoreEffect, CoreInput, Reply, Stand, WatchEdit};
use kernel::{Core, Time};
use value::{Object, Value};

use super::driver::SIGNED_OUT;
use crate::HEAP;

/// The package's ICU data, which a pack names but no pack's directory holds: the host places it
/// from the package, as a native build does.
const ICU: &str = concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../packages/embedded/dist/icu/icu.dat"
);

pub(crate) fn place(pack: &str, to: &Path) -> Result<kernel::Placed, String> {
    placing(pack, None, to)
}

/// Places `pack` as `place` does, its manifest read from the file `manifest` when one is named.
pub(super) fn placing(
    pack: &str,
    manifest: Option<&Path>,
    to: &Path,
) -> Result<kernel::Placed, String> {
    let icu = pack::Section::new("icu", runtime::ICU, 0).ok_or("no icu section")?;
    let mut files = vec![(icu.file(), ICU.to_owned())];
    if let Some(manifest) = manifest {
        files.push((
            "manifest".to_owned(),
            manifest.to_string_lossy().into_owned(),
        ));
    }
    let origin = pack::Renamed {
        files,
        rest: Box::new(pack::Directory::new(pack)),
    };
    kernel::place(&origin, &to.to_string_lossy()).map_err(|failure| failure.message)
}

/// The store schema the placed pack lays out.
pub(super) fn schema(placed: &kernel::Placed) -> Result<storage::StoreSchema, String> {
    let mut reader = value::Reader::new(&placed.store);
    binding::Schema::decode(&mut reader)
        .map_err(|refusal| binding::Failure::from(refusal).message)
        .and_then(|schema| {
            schema
                .try_into()
                .map_err(|failure: binding::Failure| failure.message)
        })
}

pub(super) const WALL_MS: f64 = 1_792_238_400_000.0;

/// docs/spec/runtime/host.yaml, Synced: the host's sync thread, counting the fences handed to it.
struct Counted {
    thread: ::host::SyncThread,
    handed: Arc<AtomicU64>,
}

impl kernel::Syncer for Counted {
    fn sync(&self, fence: storage::Fence) {
        self.handed.fetch_add(1, Ordering::AcqRel);
        self.thread.sync(fence);
    }
}

pub(super) struct Driven {
    pub(super) core: Core,
    /// docs/spec/runtime/host.yaml, Synced: the fences handed to the sync thread, its wakes, and
    /// how many of them the harness took.
    handed: Arc<AtomicU64>,
    woken: mpsc::Receiver<()>,
    taken: u64,
    pub(super) step: u32,
    call: u32,
    answers: Vec<(u32, CoreAnswer)>,
    /// The sockets the core asked for and the frames it sent, kept only for a gate that plays the
    /// deployment (`plays`), so no other gate counts them.
    pub(super) wire: Vec<CoreEffect>,
    plays: bool,
    /// The publications the core released, each with the subscribers it named, kept only for a
    /// gate that reads them.
    pub(super) published: Option<Vec<Publication>>,
    /// The token reads, closes, ticks, moves, statuses, ends and traces the core answered with,
    /// kept only for a gate that reads them.
    pub(super) heard: Option<Vec<CoreEffect>>,
    /// The slot reads and browses the core answered with, kept only for a gate that reads them.
    pub(super) peered: Option<Vec<CoreEffect>>,
    /// Every other effect the core answered with (the endpoint's, the links', shares, reports),
    /// kept only for a gate that plays the host for them.
    pub(super) others: Option<Vec<CoreEffect>>,
    held: BTreeMap<u32, Vec<u8>>,
    /// The failure the core last published for each watch, until a value replaces it.
    refused: BTreeMap<u32, String>,
    pub(super) logged: BTreeMap<Option<u32>, u64>,
    /// The landing the core's last `landed` effect named (docs/spec/fields/base.yaml, Landed).
    pub(super) landed: Option<i64>,
    /// Each call settled and what the core had published for every watch as it settled, kept
    /// only for a gate that reads them.
    pub(super) settles: Option<Vec<Settlement>>,
    /// What the core had published for every watch at the end of each reply that published any,
    /// one entry a turn, kept only for a gate that reads them (docs/spec/queries/watches.yaml,
    /// Landed, Transition).
    pub(super) turns: Option<Vec<BTreeMap<u32, Vec<u8>>>>,
    /// The store it opened, and the root its install placed, which [`Self::reopen`] opens again.
    db: String,
    root: Option<String>,
    /// The host it runs on, which it answers slots from for a gate that does not collect
    /// `peered`.
    host: Host,
    /// The host's answers the core's next turn takes: its slot reads, fills, empties and marker
    /// writes.
    owed: Vec<CoreInput<'static>>,
}

/// A host's secret slots, each by name, which outlive every core it opens over a store: a core
/// relaunched over the store reads the slot the one before it filled (docs/spec/sync/keys.yaml,
/// Slot; docs/spec/runtime/kernel.yaml, Slotted).
#[derive(Default)]
pub(super) struct Host {
    slots: BTreeMap<String, Vec<u8>>,
}

/// A call the core settled, and what it had published for each watch as it did.
pub(super) struct Settlement {
    pub(super) call: u32,
    pub(super) shown: BTreeMap<u32, Vec<u8>>,
    /// The harness's turn that carried the settle, and the sync-thread fences taken before it
    /// (docs/spec/runtime/host.yaml, Synced).
    pub(super) step: u32,
    pub(super) synced: u64,
}

pub(super) struct Publication {
    pub(super) watch: u32,
    pub(super) subscribers: Vec<u32>,
    pub(super) answer: Option<CoreAnswer>,
    pub(super) bytes: Option<u64>,
}

impl Driven {
    pub(super) fn open(pack: &str, path: &Path) -> Result<Self, String> {
        Self::opened(pack, path, false, &|_| Ok(()))
    }

    /// A core over `pack` at `path`, keeping its sockets and frames when it `plays` the deployment,
    /// its store first handed to `prepare`.
    pub(super) fn opened(
        pack: &str,
        path: &Path,
        plays: bool,
        prepare: &dyn Fn(&storage::EmbeddedStore) -> Result<(), storage::StorageError>,
    ) -> Result<Self, String> {
        Self::installing(pack, path, plays, prepare, Vec::new())
    }

    /// A core opened as `opened` opens it, handed `with` in the exchange that installs its
    /// functions, while the install is underway.
    fn installing(
        pack: &str,
        path: &Path,
        plays: bool,
        prepare: &dyn Fn(&storage::EmbeddedStore) -> Result<(), storage::StorageError>,
        with: Vec<CoreInput<'static>>,
    ) -> Result<Self, String> {
        let (driven, root) = Self::prepared(pack, None, path, plays, prepare)?;
        driven.started(root, with)
    }

    /// The core installs `root`, handed `with` in the same exchange, and starts.
    fn started(self, root: String, with: Vec<CoreInput<'static>>) -> Result<Self, String> {
        self.begun(root, with, true)
    }

    /// The core installs `root`, handed `with` in the same exchange, and starts replicating when
    /// `online`; offline it runs on its store alone, as a host given no deployment does.
    fn begun(
        mut self,
        root: String,
        with: Vec<CoreInput<'static>>,
        online: bool,
    ) -> Result<Self, String> {
        if let Some(failure) = self.install(root.clone(), None, with)? {
            return Err(format!("install: {}", failure.message));
        }
        let mut inputs = vec![CoreInput::Jobs { local: true }];
        if online {
            let options = remote_options(&root)?;
            let call = self.next_call();
            inputs.push(CoreInput::Start { call, options });
        }
        self.root = Some(root);
        self.drive(inputs)?;
        Ok(self)
    }

    /// The core closed, its store closing with it, and opened by a fresh core that installs the
    /// same root and starts, as a host's relaunch does: no watch of the closed one stands.
    pub(super) fn reopen(&mut self) -> Result<(), String> {
        let root = self.root.clone().ok_or("a core that installed no root")?;
        self.core
            .close(now(self.step + 1))
            .map_err(|error| error.to_string())?;
        let host = std::mem::take(&mut self.host);
        let fresh = Self::after(host, &self.db, self.plays, 8, self.step + 2)?;
        *self = fresh.started(root, Vec::new())?;
        Ok(())
    }

    /// The core ended with no close, as a host's crash ends it, and a fresh one opened over its
    /// store that installs the same root and starts, as the host's relaunch does.
    pub(super) fn crashed(self) -> Result<Self, String> {
        let root = self.root.clone().ok_or("a core that installed no root")?;
        self.core.crash();
        let (db, plays, step) = (self.db.clone(), self.plays, self.step);
        Self::after(self.ended(), &db, plays, 8, step + 2)?.started(root, Vec::new())
    }

    /// As [`Self::reopen`], the fresh core drawing on an entropy no other open drew, and
    /// replicating only when `online`.
    pub(super) fn relaunch(&mut self, online: bool) -> Result<(), String> {
        let root = self.root.clone().ok_or("a core that installed no root")?;
        self.core
            .close(now(self.step + 1))
            .map_err(|error| error.to_string())?;
        let host = std::mem::take(&mut self.host);
        let fresh = Self::drawing(host, &self.db, self.plays, entropy(), self.step + 2)?;
        *self = fresh.begun(root, Vec::new(), online)?;
        Ok(())
    }

    /// As [`Self::relaunch`], the fresh core's host effects kept from its first turn, as a host
    /// that answers its slots, tokens and links hears them; `between` is handed the store's path once it closed and before the fresh core opens it, as
    /// a host's backup reads its files or a restore writes them.
    pub(super) fn relaunch_between(
        &mut self,
        online: bool,
        between: &dyn Fn(&Path) -> Result<(), String>,
    ) -> Result<(), String> {
        let root = self.root.clone().ok_or("a core that installed no root")?;
        self.core
            .close(now(self.step + 1))
            .map_err(|error| error.to_string())?;
        between(Path::new(&self.db))?;
        let host = std::mem::take(&mut self.host);
        *self = Self::relaunched(host, &self.db, (self.plays, self.step), root, online)?;
        Ok(())
    }

    /// As [`Self::relaunch_between`], the core ended with no close, as a host's crash or a power
    /// cut ends it, so its store keeps its marker (docs/spec/storage/durability.md, Marker).
    pub(super) fn relaunch_crashed(self, online: bool) -> Result<Self, String> {
        let root = self.root.clone().ok_or("a core that installed no root")?;
        self.core.crash();
        let (db, plays, step) = (self.db.clone(), self.plays, self.step);
        Self::relaunched(self.ended(), &db, (plays, step), root, online)
    }

    fn relaunched(
        host: Host,
        db: &str,
        (plays, step): (bool, u32),
        root: String,
        online: bool,
    ) -> Result<Self, String> {
        let mut fresh = Self::drawing(host, db, plays, entropy(), step + 2)?;
        fresh.heard = Some(Vec::new());
        fresh.peered = Some(Vec::new());
        fresh.others = Some(Vec::new());
        fresh.published = Some(Vec::new());
        fresh.begun(root, Vec::new(), online)
    }

    /// A core over `pack` at `path` keeping its sockets, its store laid out and its core opened on
    /// entropies no other open drew: a device of its own beside others on one deployment, online,
    /// keeping the host effects its open asks for (its endpoint's listen among them).
    pub(super) fn apart(pack: &str, path: &Path) -> Result<Self, String> {
        std::fs::remove_dir_all(path).ok();
        std::fs::create_dir_all(path).map_err(|error| error.to_string())?;
        let placed = placing(pack, None, &path.join("pack"))?;
        let db = path.join("device.db").to_string_lossy().into_owned();
        {
            let schema = schema(&placed)?;
            let store =
                storage::EmbeddedStore::open(&db, "", SIGNED_OUT, entropy(), crate::KEY, now(1))
                    .map_err(|error| error.to_string())?;
            store
                .migration()
                .prepare(&schema)
                .map_err(|error| error.to_string())?;
        }
        let mut drawn = Self::drawing(Host::default(), &db, true, entropy(), 1)?;
        drawn.others = Some(Vec::new());
        drawn.started(placed.root, Vec::new())
    }

    /// A core over `pack` placed at `path`, its manifest read from `manifest` when one is named,
    /// its store laid out for the pack's schema and handed to `prepare`, and the root it installs,
    /// not yet asked.
    pub(super) fn prepared(
        pack: &str,
        manifest: Option<&Path>,
        path: &Path,
        plays: bool,
        prepare: &dyn Fn(&storage::EmbeddedStore) -> Result<(), storage::StorageError>,
    ) -> Result<(Self, String), String> {
        std::fs::remove_dir_all(path).ok();
        std::fs::create_dir_all(path).map_err(|error| error.to_string())?;
        let placed = placing(pack, manifest, &path.join("pack"))?;
        let db = path.join("device.db").to_string_lossy().into_owned();
        // The store laid out for the pack's schema before the core opens it, as a host does.
        {
            let schema = schema(&placed)?;
            let store =
                storage::EmbeddedStore::open(&db, "", SIGNED_OUT, [9; 32], crate::KEY, now(1))
                    .map_err(|error| error.to_string())?;
            store
                .migration()
                .prepare(&schema)
                .map_err(|error| error.to_string())?;
            prepare(&store).map_err(|error| error.to_string())?;
        }
        Ok((Self::core(&db, plays)?, placed.root))
    }

    /// A core over `pack` placed at `path` whose store nothing laid out, as a host's first open
    /// finds it, keeping its sockets, and the root it installs, not yet asked.
    pub(super) fn fresh(pack: &str, path: &Path) -> Result<(Self, String), String> {
        std::fs::remove_dir_all(path).ok();
        std::fs::create_dir_all(path).map_err(|error| error.to_string())?;
        let placed = placing(pack, None, &path.join("pack"))?;
        let db = path.join("device.db").to_string_lossy().into_owned();
        Ok((Self::core(&db, true)?, placed.root))
    }

    /// Answers each socket the core asked for as connected, until it asks for none; drops every
    /// frame it sent.
    pub(super) fn connect(&mut self) -> Result<(), String> {
        loop {
            let connected: Vec<CoreInput> = std::mem::take(&mut self.wire)
                .into_iter()
                .filter_map(|effect| match effect {
                    CoreEffect::Connect { socket, .. } => Some(CoreInput::Connected {
                        socket,
                        failure: None,
                    }),
                    _ => None,
                })
                .collect();
            if connected.is_empty() {
                return Ok(());
            }
            self.drive(connected)?;
        }
    }

    fn core(db: &str, plays: bool) -> Result<Self, String> {
        Self::after(Host::default(), db, plays, 7, 1)
    }

    /// A core `host` opens over the store at `db` at `step`, drawing on `seed`: a fresh host's
    /// first, or one relaunched on the host an [`Self::ended`] core left.
    pub(super) fn after(
        host: Host,
        db: &str,
        plays: bool,
        seed: u8,
        step: u32,
    ) -> Result<Self, String> {
        Self::drawing(host, db, plays, [seed; 32], step)
    }

    /// The host this core ran on, the core dropped as a host's process ends.
    pub(super) fn ended(self) -> Host {
        self.host
    }

    /// A core over the store at `db` opened at `step`, drawing on `seed`.
    fn drawing(
        host: Host,
        db: &str,
        plays: bool,
        seed: [u8; 32],
        step: u32,
    ) -> Result<Self, String> {
        let (wake, woken) = mpsc::channel();
        let handed = Arc::new(AtomicU64::new(0));
        let thread = ::host::SyncThread::open(move || {
            #[expect(clippy::unused_result_ok, reason = "a harness gone takes no wake")]
            wake.send(()).ok();
        })
        .map_err(|_| "the store's sync thread could not start".to_owned())?;
        let core = Core::open(
            db,
            "",
            SIGNED_OUT,
            seed,
            crate::KEY,
            now(step),
            Arc::new(Counted {
                thread,
                handed: Arc::clone(&handed),
            }),
        )
        .map_err(|error| error.to_string())?;
        Ok(Self {
            core,
            handed,
            woken,
            taken: 0,
            step,
            call: 0,
            answers: Vec::new(),
            wire: Vec::new(),
            plays,
            published: None,
            heard: None,
            peered: None,
            others: None,
            held: BTreeMap::new(),
            refused: BTreeMap::new(),
            logged: BTreeMap::new(),
            landed: None,
            settles: None,
            turns: None,
            db: db.to_owned(),
            root: None,
            host,
            owed: Vec::new(),
        })
    }

    /// Installs the pack at `root` under the application's `key`, handed `with` in the same
    /// exchange: the core's refusal, or `None` when it refused nothing.
    pub(super) fn install(
        &mut self,
        root: String,
        key: Option<String>,
        with: Vec<CoreInput<'static>>,
    ) -> Result<Option<binding::Failure>, String> {
        let call = self.next_call();
        let mut install = vec![CoreInput::Install {
            call,
            root,
            files: Vec::new(),
            icu: None,
            key,
            cache: None,
        }];
        install.extend(with);
        self.drive(install)?;
        match self.settled(call) {
            Some(CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure }) => {
                Ok(Some(failure))
            }
            _ => Ok(None),
        }
    }

    /// docs/spec/runtime/host.yaml, Synced: waits for the sync thread's wake of each fence still
    /// out, as a host's store thread is woken through its inbox: whether one was.
    fn settle(&mut self) -> bool {
        let mut woke = false;
        while self.taken < self.handed.load(Ordering::Acquire) {
            if self.woken.recv().is_err() {
                break;
            }
            self.taken += 1;
            woke = true;
        }
        woke
    }

    /// The turns this core ran and the sync-thread fences it took.
    pub(super) const fn ran(&self) -> (u32, u64) {
        (self.step, self.taken)
    }

    pub(super) const fn next_call(&mut self) -> u32 {
        self.call += 1;
        self.call
    }

    /// Hands the core `inputs`, then runs it until it idles.
    pub(super) fn drive(&mut self, mut inputs: Vec<CoreInput>) -> Result<(), String> {
        for _ in 0..10_000 {
            self.step += 1;
            inputs.extend(std::mem::take(&mut self.owed));
            let reply = self.core.run(now(self.step), std::mem::take(&mut inputs));
            bench_trace::phases::enter("harness read");
            let busy = self.read(&reply);
            bench_trace::phases::leave();
            if !busy? && self.owed.is_empty() && !self.settle() {
                return Ok(());
            }
        }
        Err("the core never idled".to_owned())
    }

    /// Hands the core `inputs` in one turn: whether it owes another.
    pub(super) fn once(&mut self, mut inputs: Vec<CoreInput>) -> Result<bool, String> {
        self.settle();
        self.step += 1;
        inputs.extend(std::mem::take(&mut self.owed));
        let reply = self.core.run(now(self.step), inputs);
        Ok(self.read(&reply)? || !self.owed.is_empty())
    }

    /// Whether the core is busy after `reply`, keeping the answers it settled.
    #[expect(
        clippy::too_many_lines,
        reason = "one reply's effects, each kept where its gate reads it"
    )]
    fn read(&mut self, reply: &[u8]) -> Result<bool, String> {
        let answers = &mut self.answers;
        let wire = &mut self.wire;
        let published = &mut self.published;
        let heard = &mut self.heard;
        let peered = &mut self.peered;
        let others = &mut self.others;
        let held = &mut self.held;
        let refused = &mut self.refused;
        let logged = &mut self.logged;
        let landed = &mut self.landed;
        let settles = &mut self.settles;
        let turns = &mut self.turns;
        let mut publishing = false;
        let slots = &mut self.host.slots;
        let owed = &mut self.owed;
        let plays = self.plays;
        let (step, synced) = (self.step, self.taken);
        Reply::decode(reply, &mut |input| {
            let busy = input.bool()?;
            if input.bool()? {
                input.f64()?;
            }
            while !input.rest().is_empty() {
                match CoreEffect::decode(input)? {
                    CoreEffect::Settle { call, answer } => {
                        if let Some(settles) = settles.as_mut() {
                            settles.push(Settlement {
                                call,
                                shown: held.clone(),
                                step,
                                synced,
                            });
                        }
                        answers.push((call, answer));
                    }
                    CoreEffect::Log { provider, .. } => {
                        *logged.entry(provider).or_default() += 1;
                    }
                    CoreEffect::Landed { at } => *landed = Some(at),
                    effect @ (CoreEffect::Connect { .. } | CoreEffect::Send { .. }) if plays => {
                        wire.push(effect);
                    }
                    effect @ (CoreEffect::Slot { .. }
                    | CoreEffect::Fill { .. }
                    | CoreEffect::Empty { .. }
                    | CoreEffect::Mark { .. }
                    | CoreEffect::Browse { .. }) => match peered.as_mut() {
                        Some(peered) => peered.push(effect),
                        None => answer(effect, slots, owed),
                    },
                    effect @ (CoreEffect::Auth { .. }
                    | CoreEffect::Close { .. }
                    | CoreEffect::Tick { .. }
                    | CoreEffect::Moved { .. }
                    | CoreEffect::Status { .. }
                    | CoreEffect::Ended { .. }
                    | CoreEffect::Keys { .. }
                    | CoreEffect::Trace { .. }) => {
                        if let Some(heard) = heard.as_mut() {
                            heard.push(effect);
                        }
                    }
                    CoreEffect::Publish {
                        watch,
                        subscribers,
                        answer,
                        edits,
                        puts,
                        ..
                    } => {
                        publishing = true;
                        let (answer, bytes) = match (answer, &edits) {
                            (None, Some(edits)) => {
                                let puts = puts.unwrap_or_default();
                                let landed = super::edited::apply(
                                    held.get(&watch).map_or(&[][..], Vec::as_slice),
                                    edits,
                                    &puts,
                                )?;
                                let bytes = carried(edits, &puts);
                                (Some(CoreAnswer::Returned { value: landed }), Some(bytes))
                            }
                            (Some(CoreAnswer::Returned { value }), _) => {
                                let bytes = Some(value.len() as u64);
                                (Some(CoreAnswer::Returned { value }), bytes)
                            }
                            (answer, _) => (answer, None),
                        };
                        match &answer {
                            Some(CoreAnswer::Returned { value }) => {
                                held.insert(watch, value.clone());
                                refused.remove(&watch);
                            }
                            Some(
                                CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure },
                            ) => {
                                refused.insert(
                                    watch,
                                    format!(
                                        "{} {}",
                                        failure.code.as_deref().unwrap_or("uncoded"),
                                        failure.message
                                    ),
                                );
                            }
                            _ => {}
                        }
                        if let Some(published) = published.as_mut() {
                            published.push(Publication {
                                watch,
                                subscribers,
                                answer,
                                bytes,
                            });
                        }
                    }
                    effect => {
                        if let Some(others) = others.as_mut() {
                            others.push(effect);
                        }
                    }
                }
            }
            if publishing && let Some(turns) = turns.as_mut() {
                turns.push(held.clone());
            }
            Ok(busy)
        })
        .map_err(|failure| failure.message)
    }

    /// The failure the core last published for `watch`, none once a value replaced it.
    pub(super) fn refused(&self, watch: u32) -> Option<&str> {
        self.refused.get(&watch).map(String::as_str)
    }

    /// The value the core last published for `watch`.
    pub(super) fn shown(&self, watch: u32) -> Option<&[u8]> {
        self.held.get(&watch).map(Vec::as_slice)
    }

    /// What the core answered `call`, once it settled.
    pub(super) fn settled(&mut self, call: u32) -> Option<CoreAnswer> {
        let at = self
            .answers
            .iter()
            .position(|(settled, _)| *settled == call)?;
        Some(self.answers.swap_remove(at).1)
    }

    /// Calls `name` with `args` as a `kind`, and answers what it returned, once it settled.
    pub(super) fn call(
        &mut self,
        kind: CallKind,
        name: &str,
        args: &Value,
    ) -> Result<Option<Value>, String> {
        let call = self.next_call();
        self.drive(vec![CoreInput::Call {
            call,
            request: request(kind, name, args),
        }])?;
        let Some(answer) = self.settled(call) else {
            return Ok(None);
        };
        match answer {
            CoreAnswer::Returned { value } => {
                bench_trace::phases::enter("harness decode");
                let decoded = Value::decode(&value);
                bench_trace::phases::leave();
                decoded
                    .map(Some)
                    .map_err(|_| format!("{name} returned bytes that are not a value"))
            }
            CoreAnswer::Threw { failure } | CoreAnswer::Failed { failure } => {
                Err(format!("{name} failed: {}", failure.message))
            }
            _ => Err(format!("{name} did not return")),
        }
    }

    /// A note inserted offline: its local id, which no settlement maps.
    pub(super) fn note(&mut self) -> Result<Value, String> {
        self.call(
            CallKind::Mutation,
            "notes:create",
            &Value::Object(Object::new()),
        )?
        .ok_or_else(|| "notes:create did not settle".to_owned())
    }

    /// The allocations one turn with `inputs` takes, the core run until it idles.
    fn turn(&mut self, inputs: Vec<CoreInput>) -> Result<u64, String> {
        let (usage, driven) = HEAP.measure(|| self.drive(inputs));
        driven?;
        Ok(usage.blocks)
    }
}

pub(crate) fn now(step: u32) -> Time {
    Time::decode(f64::from(step), WALL_MS + f64::from(step)).unwrap_or(Time::ZERO)
}

static OPENS: AtomicU64 = AtomicU64::new(0);

/// docs/engineering/shape.yaml, Entropy: each open's seed differs, as a host's system entropy does.
/// Opens' seeds counted from the first again, so a world built anew draws the seeds it drew
/// before (`paired/oracle.rs`: a trial replays from its tape alone).
pub(crate) fn entropy_reset() {
    OPENS.store(0, Ordering::Relaxed);
}

pub(crate) fn entropy() -> [u8; 32] {
    let mut seed = [7; 32];
    seed[..8].copy_from_slice(&OPENS.fetch_add(1, Ordering::Relaxed).to_le_bytes());
    seed
}

/// A call of `name`: the core pushes a replicated mutation under an id it mints.
pub(crate) fn request(kind: CallKind, name: &str, args: &Value) -> CallRequest {
    CallRequest {
        kind,
        name: name.to_owned(),
        args: args.encode(),
        stand: Stand::Any,
        internal: false,
        replay: None,
        job: None,
        landed: None,
    }
}

/// The allocations (blocks, then bytes) of `name` called as a `kind` with `args`, once warmed by an
/// identical call.
fn measured(
    driven: &mut Driven,
    kind: CallKind,
    name: &str,
    args: &Value,
) -> Result<(u64, u64), String> {
    split(driven, kind, name, args).map(|(blocks, bytes, _)| (blocks, bytes))
}

/// [`measured`], and the allocations of the measured call by phase of the core, `[entries,
/// allocations, bytes]` each.
fn split(
    driven: &mut Driven,
    kind: CallKind,
    name: &str,
    args: &Value,
) -> Result<(u64, u64, bench_trace::phases::Totals), String> {
    driven.call(kind, name, args)?;
    bench_trace::phases::clear();
    let (usage, called) = HEAP.measure(|| driven.call(kind, name, args));
    let phases = bench_trace::phases::take();
    called?;
    Ok((usage.blocks, usage.allocated, phases))
}

/// The allocations of a local query that reads nothing and returns no row, which every local
/// query's run over a core costs. A replicated query is no control: its first answer is a hosted
/// watch's, the deployment's copy, so the core runs no handler for it.
fn empty_call(pack: &str, dir: &Path) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join("empty-call"))?;
    let mut args = Object::new();
    args.insert("count", Value::Float64(0.0));
    phased(
        "system get control",
        &mut driven,
        "local/linear:rows",
        &Value::Object(args),
    )
}

/// The allocations of the query `name` called with `args`, its phases printed under `label`.
fn phased(label: &str, driven: &mut Driven, name: &str, args: &Value) -> Result<u64, String> {
    let (blocks, _, phases) = split(driven, CallKind::Query, name, args)?;
    let mut placed = 0;
    for (phase, [entries, allocations, held]) in &phases {
        placed += allocations;
        println!(
            "{label}: phase {phase}: {entries} entries, {allocations} allocations, {held} bytes"
        );
    }
    println!(
        "{label}: in no phase: {} allocations",
        blocks.saturating_sub(placed)
    );
    Ok(blocks)
}

/// A core holding `n` pending scheduled jobs, and the id of the last.
fn jobs(pack: &str, path: &Path, n: u32) -> Result<(Driven, Value), String> {
    let mut driven = Driven::open(pack, path)?;
    let mut last = Value::Null;
    let mut left = n;
    while left > 0 {
        let batch = left.min(100);
        let mut args = Object::new();
        args.insert("n", Value::Float64(f64::from(batch)));
        last = driven
            .call(
                CallKind::Mutation,
                "local/jobs:jobsSchedule",
                &Value::Object(args),
            )?
            .ok_or_else(|| "jobsSchedule did not settle".to_owned())?;
        left -= batch;
    }
    Ok((driven, last))
}

/// The allocations of a point read of the last of `n` scheduled jobs.
fn system_get(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let (mut driven, last) = jobs(pack, &dir.join(format!("get-{n}")), n)?;
    phased(
        &format!("system get {n}"),
        &mut driven,
        "local/jobs:jobGet",
        &id(last),
    )
}

/// The allocations of the first row of the jobs table, of `n`.
fn system_take(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let (mut driven, _) = jobs(pack, &dir.join(format!("take-{n}")), n)?;
    measured(
        &mut driven,
        CallKind::Query,
        "local/jobs:jobsFirst",
        &Value::Object(Object::new()),
    )
    .map(|(blocks, _)| blocks)
}

/// The allocations of five bounded ranges of `n` scheduled jobs, each read `take(1)`.
fn system_range(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let (mut driven, last) = jobs(pack, &dir.join(format!("range-{n}")), n)?;
    let counts = driven
        .call(CallKind::Query, "local/jobs:jobsRanged", &id(last.clone()))?
        .ok_or_else(|| "jobsRanged did not settle".to_owned())?;
    let expected = [0.0, 0.0, 0.0, 1.0, 1.0].map(Value::Float64);
    if counts.as_array() != Some(&expected[..]) {
        return Err(format!("jobsRanged over {n} jobs miscounted a range"));
    }
    measured(
        &mut driven,
        CallKind::Query,
        "local/jobs:jobsRanged",
        &id(last),
    )
    .map(|(blocks, _)| blocks)
}

/// The bytes a mutation's search stream allocates past the fifty 16 KiB rows the mutation staged
/// before it: the mutation run with the stream less the mutation run without it. The stream reads
/// its `n` matching rows a row at a time, in as many chunks as `n` has doublings.
fn search_overlay(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("search-{n}")))?;
    let text = |held: &str| Value::String(held.to_owned());
    let mut seed = Object::new();
    seed.insert("run", text("scale"));
    seed.insert("n", Value::Float64(f64::from(n)));
    seed.insert("title", text("alpha"));
    driven.call(CallKind::Mutation, "titles:seedMany", &Value::Object(seed))?;
    let staged = |search: bool| {
        let mut args = Object::new();
        args.insert("run", text("scale"));
        args.insert("query", text("alpha"));
        args.insert("staged", Value::Float64(50.0));
        args.insert("size", Value::Float64(16_384.0));
        args.insert("search", Value::Boolean(search));
        Value::Object(args)
    };
    let found = driven.call(CallKind::Mutation, "titles:stagedSearch", &staged(true))?;
    if found != Some(Value::Float64(f64::from(n))) {
        return Err(format!("stagedSearch over {n} titles did not count {n}"));
    }
    let (_, without) = measured(
        &mut driven,
        CallKind::Mutation,
        "titles:stagedSearch",
        &staged(false),
    )?;
    let (_, with) = measured(
        &mut driven,
        CallKind::Mutation,
        "titles:stagedSearch",
        &staged(true),
    )?;
    Ok(with.saturating_sub(without))
}

/// The bytes allocated reading an issue whose description is `n` bytes: the store hands the
/// handler its row as a page, read once.
fn page_read(pack: &str, dir: &Path, n: usize) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("page-{n}")))?;
    let mut row = Object::new();
    for (name, text) in [
        ("key", "ISS-1"),
        ("team", "core"),
        ("state", "open"),
        ("assignee", "user"),
        ("title", "A page of one row"),
    ] {
        row.insert(name, Value::String(text.to_owned()));
    }
    row.insert("description", Value::String("x".repeat(n)));
    for name in ["priority", "sortOrder", "createdAt", "updatedAt"] {
        row.insert(name, Value::Float64(1.0));
    }
    let mut args = Object::new();
    args.insert("rows", Value::Array(vec![Value::Object(row)]));
    let ids = driven
        .call(
            CallKind::Mutation,
            "local/linear:insertIssues",
            &Value::Object(args),
        )?
        .ok_or_else(|| "insertIssues did not settle".to_owned())?;
    let issue = ids
        .as_array()
        .and_then(<[Value]>::first)
        .cloned()
        .ok_or_else(|| "insertIssues returned no id".to_owned())?;
    let mut args = Object::new();
    args.insert("id", issue);
    let (_, bytes, phases) = split(
        &mut driven,
        CallKind::Query,
        "local/linear:get",
        &Value::Object(args),
    )?;
    for (phase, [entries, blocks, held]) in &phases {
        println!(
            "page read {n} bytes: phase {phase}: {entries} entries, {blocks} allocations, {held} bytes allocated per point read"
        );
    }
    let attributed: u64 = phases.iter().map(|(_, [_, _, held])| held).sum();
    println!(
        "page read {n} bytes: in no phase: {} bytes allocated per point read",
        bytes.saturating_sub(attributed)
    );
    Ok(bytes)
}

pub(super) fn id(note: Value) -> Value {
    let mut args = Object::new();
    args.insert("id", note);
    Value::Object(args)
}

fn echo(note: Value) -> Value {
    let mut args = Object::new();
    args.insert("text", Value::String(String::new()));
    args.insert("note", note);
    Value::Object(args)
}

/// The allocations of a turn that moves nothing while `n` hosted watches wait for their rows.
fn watches(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("watches-{n}")))?;
    let mut inputs = Vec::new();
    for watch in 1..=n {
        let note = driven.note()?;
        inputs.push(CoreInput::Watch {
            watch,
            provider: 0,
            request: request(CallKind::Query, "history:get", &id(note)),
            hosted: true,
        });
    }
    driven.drive(inputs)?;
    driven.turn(Vec::new())?;
    driven.turn(Vec::new())
}

/// The allocations of a commit of a row no waiting action names while `n` actions of the
/// deployment's wait for their ids to map.
fn actions(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("actions-{n}")))?;
    let mut inputs = Vec::new();
    for _ in 0..n {
        let note = driven.note()?;
        let call = driven.next_call();
        inputs.push(CoreInput::Call {
            call,
            request: request(CallKind::Action, "actions:echo", &echo(note)),
        });
    }
    driven.drive(inputs)?;
    let call = driven.next_call();
    driven.turn(vec![CoreInput::Call {
        call,
        request: request(
            CallKind::Mutation,
            "notes:create",
            &Value::Object(Object::new()),
        ),
    }])
}

/// The allocations a commit of a row no hosted call names takes beyond one with nothing waiting,
/// while `n` hosted mutations queue for a session and `n` hosted queries wait to be sent on one;
/// each commit's allocations printed by phase.
fn queued(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("queued-{n}")))?;
    driven.drive(vec![CoreInput::Connected {
        socket: 1,
        failure: Some(binding::HostFailure {
            kind: binding::HostFailureKind::Refused,
            message: "the gate's host refuses".to_owned(),
        }),
    }])?;
    let commit = |driven: &mut Driven| {
        let call = driven.next_call();
        driven.turn(vec![CoreInput::Call {
            call,
            request: request(
                CallKind::Mutation,
                "notes:create",
                &Value::Object(Object::new()),
            ),
        }])
    };
    let notes = (0..n)
        .map(|_| driven.note())
        .collect::<Result<Vec<_>, _>>()?;
    commit(&mut driven)?;
    let owned = |driven: &mut Driven, which: &str| -> Result<u64, String> {
        bench_trace::phases::clear();
        let blocks = commit(driven)?;
        for (phase, [entries, blocks, held]) in &bench_trace::phases::take() {
            println!(
                "queued hosted calls {n}: phase {phase}: {entries} entries, {blocks} allocations, {held} bytes in the {which} commit"
            );
        }
        Ok(blocks)
    };
    let bare = owned(&mut driven, "bare")?;
    let mut inputs = Vec::new();
    for (watch, note) in (1..=n).zip(notes) {
        inputs.push(CoreInput::Watch {
            watch,
            provider: 0,
            request: request(CallKind::Query, "history:get", &id(note.clone())),
            hosted: true,
        });
        let call = driven.next_call();
        inputs.push(CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "history:save", &id(note)),
        });
    }
    driven.drive(inputs)?;
    driven.turn(Vec::new())?;
    let measured = owned(&mut driven, "measured")?;
    Ok(measured.saturating_sub(bare))
}

/// The hosted entries one turn of the running session's tick examines while `n` hosted queries
/// wait on an identity the store does not stand in and `n` hosted mutations are with the session.
fn ticked(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("ticked-{n}")))?;
    let notes = (0..n)
        .map(|_| driven.note())
        .collect::<Result<Vec<_>, _>>()?;
    let mut inputs = Vec::new();
    for (watch, note) in (1..=n).zip(notes) {
        let mut asked = request(CallKind::Query, "history:get", &id(note.clone()));
        asked.stand = Stand::Partition {
            key: "elsewhere".to_owned(),
        };
        inputs.push(CoreInput::Watch {
            watch,
            provider: 0,
            request: asked,
            hosted: true,
        });
        let call = driven.next_call();
        inputs.push(CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "history:save", &id(note)),
        });
    }
    driven.drive(inputs)?;
    driven.drive(Vec::new())?;
    let before = driven.core.hosted_visits();
    driven.drive(vec![CoreInput::Connected {
        socket: 1,
        failure: Some(binding::HostFailure {
            kind: binding::HostFailureKind::Refused,
            message: "the gate's host refuses".to_owned(),
        }),
    }])?;
    Ok(driven.core.hosted_visits() - before)
}

pub(super) fn watch_args(run: &str, fields: &[(&str, f64)]) -> Value {
    let mut args = Object::new();
    args.insert("run", Value::String(run.to_owned()));
    for (name, number) in fields {
        args.insert(*name, Value::Float64(*number));
    }
    Value::Object(args)
}

fn bump(driven: &mut Driven, run: &str, body: &str) -> Result<u64, String> {
    let mut args = Object::new();
    args.insert("run", Value::String(run.to_owned()));
    args.insert("n", Value::Float64(0.0));
    args.insert("body", Value::String(body.to_owned()));
    let (usage, called) =
        HEAP.measure(|| driven.call(CallKind::Mutation, "watch:bump", &Value::Object(args)));
    called?;
    Ok(usage.blocks)
}

fn watch_query(driven: &mut Driven, watch: u32, name: &str, args: &Value) -> Result<(), String> {
    driven.drive(vec![CoreInput::Watch {
        watch,
        provider: 0,
        request: request(CallKind::Query, name, args),
        hosted: false,
    }])
}

/// The allocations of a write of the one row `n` watches' point reads share a key for, `n - 1` of
/// them candidates its row fails and one a hit.
fn write_stab(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("stab-{n}")))?;
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &watch_args("r", &[("count", 1.0), ("bytes", 8.0)]),
    )?;
    for at in 0..n {
        let low = f64::from(at);
        let args = watch_args("r", &[("lo", low), ("hi", low + 1.0)]);
        watch_query(&mut driven, at + 1, "watch:window", &args)?;
    }
    bump(&mut driven, "r", "0:aaaaaa")?;
    bump(&mut driven, "r", "0:bbbbbb")
}

/// The answers of the watch of row 0 among `n` watched rows that show the write of a job the device
/// ran: `local/jobs:jobsOverwrite` schedules `local/shapes:overwrite` of row 0 at once.
fn job_reran(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("job-{n}")))?;
    driven.call(
        CallKind::Mutation,
        "local/shapes:insert",
        &watch_args(
            "j",
            &[("from", 0.0), ("count", f64::from(n)), ("bytes", 8.0)],
        ),
    )?;
    for at in 0..n {
        let args = watch_args("j", &[("n", f64::from(at))]);
        watch_query(&mut driven, at + 1, "local/shapes:point", &args)?;
    }
    driven.published = Some(Vec::new());
    driven.call(
        CallKind::Mutation,
        "local/jobs:jobsOverwrite",
        &watch_args("j", &[("n", 0.0)]),
    )?;
    let shown = driven
        .published
        .take()
        .unwrap_or_default()
        .into_iter()
        .filter(|publication| publication.subscribers.contains(&1))
        .filter(|publication| match &publication.answer {
            Some(CoreAnswer::Returned { value }) => matches!(
                Value::decode(value),
                Ok(Value::Object(row)) if matches!(row.get("body"), Some(Value::String(body)) if body.starts_with("7:"))
            ),
            _ => false,
        })
        .count();
    Ok(u64::try_from(shown).unwrap_or(u64::MAX))
}

/// The allocations a rerun of one watch of `p` point reads takes when one of them moves, beyond
/// those of a rerun that moves none.
fn point_refile(pack: &str, dir: &Path, p: u32) -> Result<u64, String> {
    refile(pack, dir, p, "watch:points", "1000000:cccc", "refile")
}

/// The allocations a rerun of one watch of `p` point reads takes when it reads one more, between
/// two it already read, beyond those of a rerun that reads the same.
fn point_insert(pack: &str, dir: &Path, p: u32) -> Result<u64, String> {
    refile(pack, dir, p, "watch:inserted", "1:cccc", "insert")
}

fn refile(
    pack: &str,
    dir: &Path,
    p: u32,
    query: &str,
    moving: &str,
    label: &str,
) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("{label}-{p}")))?;
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &watch_args("r:ctl", &[("count", 1.0), ("bytes", 8.0)]),
    )?;
    watch_query(
        &mut driven,
        1,
        query,
        &watch_args("r", &[("count", f64::from(p))]),
    )?;
    bump(&mut driven, "r:ctl", "0:aaaaaa")?;
    let unmoved = bump(&mut driven, "r:ctl", "0:bbbbbb")?;
    let moved = bump(&mut driven, "r:ctl", moving)?;
    Ok(moved.saturating_sub(unmoved))
}

/// A host's answer to a slot read, fill, empty or marker write, its slots kept in `slots`: a
/// marker it holds none of, for no restore reaches the bench's stores (docs/spec/sync/keys.yaml,
/// Slot).
pub(super) fn answer(
    effect: CoreEffect,
    slots: &mut BTreeMap<String, Vec<u8>>,
    owed: &mut Vec<CoreInput<'static>>,
) {
    owed.push(match effect {
        CoreEffect::Slot { op, name, .. } => CoreInput::Slotted {
            op,
            secret: slots.get(&name).cloned(),
            failure: None,
            marker: true,
        },
        CoreEffect::Fill {
            op, name, secret, ..
        } => {
            slots.insert(name, secret);
            CoreInput::Filled { op, failure: None }
        }
        CoreEffect::Empty { op, name, .. } => {
            slots.remove(&name);
            CoreInput::Emptied { op, failure: None }
        }
        CoreEffect::Mark { op, .. } => CoreInput::Marked { op, failure: None },
        _ => return,
    });
}

/// The sleeping-action entries one idle exchange examines while `n` actions sleep.
fn sleepers(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("sleepers-{n}")))?;
    let mut args = Object::new();
    args.insert("ms", Value::Float64(1e12));
    let args = Value::Object(args);
    for _ in 0..n {
        driven.call(CallKind::Action, "local/linear:sleeper", &args)?;
    }
    let before = driven.core.sleeping_visits();
    driven.step += 1;
    driven.core.run(now(driven.step), Vec::new());
    Ok(driven.core.sleeping_visits() - before)
}

/// The allocations of the action that reads `count` rows through a nested query, which answers
/// how many it read.
fn nested(driven: &mut Driven, count: u32) -> Result<u64, String> {
    let mut args = Object::new();
    args.insert("count", Value::Float64(f64::from(count)));
    let args = Value::Object(args);
    let name = "local/linear:rowsNested";
    let answer = driven.call(CallKind::Action, name, &args)?;
    if answer != Some(Value::Float64(f64::from(count))) {
        return Err(format!("{name} did not read {count} rows"));
    }
    measured(driven, CallKind::Action, name, &args).map(|(blocks, _)| blocks)
}

/// The allocations an action takes to read `count` rows through a nested query, beyond those of
/// the same action reading none, as a percentage of the allocations of one decode of the rows.
fn nested_decodes(pack: &str, dir: &Path, count: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("rows-{count}")))?;
    let none = nested(&mut driven, 0)?;
    let read = nested(&mut driven, count)?;
    let mut held = Vec::new();
    for n in 0..count {
        let mut row = Object::new();
        row.insert("key", Value::String(format!("row-{n}")));
        row.insert("n", Value::Float64(f64::from(n)));
        held.push(Value::Object(row));
    }
    let bytes = Value::Array(held).encode();
    let (usage, decoded) = HEAP.measure(|| Value::decode(&bytes));
    decoded.map_err(|_| "rows did not decode".to_owned())?;
    Ok(100 * read.saturating_sub(none) / usage.blocks.max(1))
}

/// The kernel's readers index, driven through watches of the bench application.
fn watch_laws(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let mut pass = true;
    let (small, large) = (write_stab(pack, dir, n)?, write_stab(pack, dir, 10 * n)?);
    pass &= super::flat(
        "D11",
        "write stab",
        "allocations per write with n candidate point reads",
        u64::from(n),
        small,
        large,
    );
    let points = 100;
    let (small, large) = (
        point_refile(pack, dir, points)?,
        point_refile(pack, dir, 10 * points)?,
    );
    pass &= super::flat(
        "D12",
        "point re-file",
        "allocations per changed point of a rerun, beyond an unchanged one",
        u64::from(points),
        small,
        large,
    );
    let (small, large) = (
        point_insert(pack, dir, points)?,
        point_insert(pack, dir, 10 * points)?,
    );
    pass &= super::one(
        "Unreplicated",
        "job write reruns its watch",
        "answers of the written row's watch showing the job's write",
        u64::from(n),
        job_reran(pack, dir, n)?,
        job_reran(pack, dir, 10 * n)?,
    );
    pass &= super::flat(
        "D15",
        "point insert",
        "allocations per point a rerun adds among its others, beyond an unchanged rerun",
        u64::from(points),
        small,
        large,
    );
    Ok(pass)
}

/// The entries a hosted abandon and a turn's took examine, per call, as the calls parked on one
/// offline-minted row and the mutations loading behind an unreached field grow tenfold.
pub(crate) fn waiter_laws(n: u32) -> bool {
    let per = |total: u64, calls: u32| total / u64::from(calls).max(1);
    let abandoned = |calls: u32| per(kernel::Abandoned::new(calls).abandon(), calls);
    let took = |calls: u32| per(kernel::Untaken::new(calls).took(), calls);
    super::flat(
        "D32",
        "parked calls abandoned",
        "parked entries examined per action parked and abandoned on one offline-minted row",
        u64::from(n),
        abandoned(n),
        abandoned(10 * n),
    ) & super::flat(
        "D33",
        "loading mutations took",
        "calls examined by took per mutation a turn loads behind an unreached field",
        u64::from(n),
        took(n),
        took(10 * n),
    )
}

/// The hosted calls that wait for a session, as a commit of the device's own meets them.
fn hosted_laws(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let (small, large) = (queued(pack, dir, n)?, queued(pack, dir, 10 * n)?);
    let (pending, pending_large) = (actions(pack, dir, n)?, actions(pack, dir, 10 * n)?);
    let waiting = super::flat(
        "D1",
        "pending actions",
        "allocations per unrelated commit",
        u64::from(n),
        pending,
        pending_large,
    );
    let (ticks, ticks_large) = (ticked(pack, dir, n)?, ticked(pack, dir, 10 * n)?);
    let ticking = super::flat(
        "D14",
        "hosted calls through a tick",
        "hosted entries examined by a running session's tick",
        u64::from(n),
        ticks,
        ticks_large,
    );
    Ok(waiting
        & ticking
        & super::flat(
            "D13",
            "queued hosted calls",
            "allocations per unrelated commit",
            u64::from(n),
            small,
            large,
        ))
}

/// What reading a retained result back costs a rerun as the rows it returns grow: the store asked
/// only of the row written, and the rows decoded once.
fn retained_laws(pack: &str, dir: &Path) -> Result<bool, String> {
    let rows = 100;
    let (small, large) = (
        retained_rerun(pack, dir, rows, false)?,
        retained_rerun(pack, dir, 10 * rows, false)?,
    );
    let mut pass = super::flat(
        "D16",
        "uncovered watch",
        "store lookups and scans of a rerun one written row moves, beyond the store's own",
        u64::from(rows),
        small.operations,
        large.operations,
    );
    let beyond = |rerun: &Rerun| rerun.blocks.saturating_sub(rerun.decode);
    pass &= super::flat(
        "D17",
        "retained rerun decodes",
        "allocations of a rerun one written row moves, past one decode of its rows and the store's own",
        u64::from(rows),
        beyond(&small),
        beyond(&large),
    );
    let (small, large) = (
        retained_rerun(pack, dir, rows, true)?,
        retained_rerun(pack, dir, 10 * rows, true)?,
    );
    pass &= super::flat(
        "D18",
        "covered watch readback",
        "bytes a covered result's readback and filing allocate for one written row its id keeps",
        u64::from(rows),
        small.heard,
        large.heard,
    );
    let refiled = |rows: usize| {
        let mut refiled = kernel::Refiled::new(rows);
        HEAP.measure(|| refiled.refile()).0.blocks
    };
    let (small, large) = (
        point_results(pack, dir, rows)?,
        point_results(pack, dir, 10 * rows)?,
    );
    let held = small <= 1 && large <= 1;
    println!(
        "{}",
        super::gate(
            "D20",
            "offline point call result keys",
            "reads and scans of retained results by an offline call of a query without paginationOpts",
            (u64::from(rows), u64::from(10 * rows)),
            (small, large),
            "<= 1",
            held,
        )
    );
    pass &= held;
    pass &= super::flat(
        "D19",
        "disclosed refile",
        "allocations of a rerun reading one more held field beside the rows it read before",
        1_000,
        refiled(1_000),
        refiled(10_000),
    );
    let (small, large) = (
        super::localized::landed(pack, dir, rows)?,
        super::localized::landed(pack, dir, 10 * rows)?,
    );
    pass &= super::none(
        "D30",
        "unpaired reruns",
        "reruns of a retained answer as the rows it names land under their own hosted ids",
        u64::from(rows),
        small.reruns,
        large.reruns,
    );
    pass &= super::flat(
        "D31",
        "unpaired walk",
        "hosted ids a retained answer walks a row landed under its own hosted id",
        u64::from(rows),
        small.walked,
        large.walked,
    );
    Ok(pass)
}

/// The reads and scans of the retained results' keyspaces that one offline call of `cards:one`
/// makes over `cards` rows the device wrote: the result at its own key, and no other key's, since
/// a query without `paginationOpts` shares its span with none (docs/spec/queries/pagination.yaml,
/// Complete).
fn point_results(pack: &str, dir: &Path, cards: u32) -> Result<u64, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("point-{cards}")))?;
    driven.drive(vec![CoreInput::Network { online: false }])?;
    for n in 0..cards {
        let mut args = Object::new();
        args.insert("n", Value::Float64(f64::from(n)));
        driven.call(CallKind::Mutation, "cards:seed", &Value::Object(args))?;
    }
    let mut args = Object::new();
    args.insert("n", Value::Float64(f64::from(cards / 2)));
    let args = Value::Object(args);
    driven.call(CallKind::Query, "cards:one", &args)?;
    let mut failure = None;
    let keyspaces = storage::operated(&mut || {
        if let Err(error) = driven.call(CallKind::Query, "cards:one", &args) {
            failure = Some(error);
        }
        Ok(())
    })
    .map_err(|error| error.to_string())?;
    if let Some(error) = failure {
        return Err(error);
    }
    Ok(keyspaces
        .iter()
        .filter(|(label, _)| label.starts_with("Result"))
        .map(|(_, [reads, _, scans])| reads + scans)
        .sum())
}

/// `retained <pack> [dir]`: the retained rerun's laws alone (D16 to D20, D30, D31).
pub(crate) fn retained(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale retained <pack> [dir]");
        return ExitCode::FAILURE;
    };
    bench_trace::phased();
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("retained-scale"),
        std::path::PathBuf::from,
    );
    let measured = retained_laws(pack, &dir);
    std::fs::remove_dir_all(&dir).ok();
    match measured {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("retained: {error}");
            ExitCode::FAILURE
        }
    }
}

/// What an exchange and a run's answer cost as sleeping actions and returned rows grow.
fn exchange_laws(pack: &str, dir: &Path, n: u32) -> Result<bool, String> {
    let mut pass = true;
    let (small, large) = (sleepers(pack, dir, n)?, sleepers(pack, dir, 10 * n)?);
    pass &= super::flat(
        "A7",
        "sleeping actions",
        "sleeping entries examined per exchange",
        u64::from(n),
        small,
        large,
    );
    let rows = 100;
    let (small, large) = (
        nested_decodes(pack, dir, rows)?,
        nested_decodes(pack, dir, 10 * rows)?,
    );
    let pass_rows = small <= 110 && large <= 110;
    println!(
        "{}",
        super::gate(
            "A9",
            "query result decodes",
            "percent of one decode of the rows, allocated by an action reading them through a nested query",
            (u64::from(rows), u64::from(10 * rows)),
            (small, large),
            "<= 110",
            pass_rows,
        )
    );
    pass &= pass_rows;
    Ok(pass)
}

/// A deployment the core speaks to over its one socket, as the sync endpoint answers it: the
/// watch's page holds `rows` rows of `watch`, its result either splicing each in (`covered`) or
/// holding each inline, so no row covers it; pushes stay unanswered, so a row the device writes
/// stays its own.
pub(super) struct Played {
    pub(super) socket: u32,
    pub(super) version: u64,
    pub(super) rows: u32,
    pub(super) covered: bool,
    /// The watches' `open`s it answered.
    pub(super) opens: u64,
}

impl Played {
    /// The page of the watch's `open`: its rows, and its result.
    fn page(&self) -> String {
        let mut members = Vec::new();
        let mut changes = Vec::new();
        let mut skeleton = Vec::new();
        let mut spliced = Vec::new();
        for at in 0..self.rows {
            let id = super::store::convex_id(usize::try_from(at).unwrap_or(usize::MAX));
            members.push(format!(r#"{{"table":"watch","rowId":"{id}"}}"#));
            changes.push(format!(
                r#"{{"table":"watch","rowId":"{id}","fields":{{"_creationTime":{at},"run":"r","n":{at},"body":"{at}:x"}}}}"#
            ));
            if self.covered {
                skeleton.push("null".to_owned());
                spliced.push(format!(
                    r#"{{"path":"/{at}","table":"watch","rowId":"{id}"}}"#
                ));
            } else {
                skeleton.push(format!(
                    r#"{{"_id":"{id}","_creationTime":{at},"run":"r","n":{at},"body":"{at}:x"}}"#
                ));
            }
        }
        format!(
            r#"{{"members":[[{}]],"changes":[[{}]],"files":[],"result":[{}],"resultRows":[{}],"resultHash":"r"}}"#,
            members.join(","),
            changes.join(","),
            skeleton.join(","),
            spliced.join(",")
        )
    }

    /// Answers every frame the core sent until it sends none.
    pub(super) fn answer(&mut self, driven: &mut Driven) -> Result<(), String> {
        loop {
            let mut replies = Vec::new();
            for effect in std::mem::take(&mut driven.wire) {
                match effect {
                    CoreEffect::Connect { socket, .. } => {
                        self.socket = socket;
                        replies.push(CoreInput::Connected {
                            socket,
                            failure: None,
                        });
                    }
                    CoreEffect::Send { message, .. } => {
                        if let Some(text) = self.reply(&message)? {
                            replies.push(CoreInput::Frame {
                                socket: self.socket,
                                text: text.into(),
                            });
                        }
                    }
                    _ => {}
                }
            }
            if replies.is_empty() {
                return Ok(());
            }
            driven.drive(replies)?;
        }
    }

    pub(super) fn reply(&mut self, message: &str) -> Result<Option<String>, String> {
        let frame: serde_json::Value =
            serde_json::from_str(message).map_err(|error| error.to_string())?;
        match frame["type"].as_str() {
            Some("ModifyQuerySet") => {
                let new = frame["newVersion"].as_u64().unwrap_or(0);
                let mut updates = Vec::new();
                for add in frame["modifications"].as_array().into_iter().flatten() {
                    let query = add["queryId"].as_u64().unwrap_or(0);
                    let request = &add["args"][0]["request"];
                    if add["type"] == "Add" && request["kind"] == "identity" {
                        updates.push(format!(
                            r#"{{"type":"QueryUpdated","queryId":{query},"value":{},"logLines":[]}}"#,
                            super::driver::signed_out()
                        ));
                    }
                    if add["type"] == "Add" && request["kind"] == "open" {
                        self.opens += 1;
                        updates.push(format!(
                            r#"{{"type":"QueryUpdated","queryId":{query},"value":{{"pages":[{}],"spans":[{{"at":0}}]}},"logLines":[]}}"#,
                            self.page()
                        ));
                    }
                    // None of the page's rows is a record of the device's.
                    if add["type"] == "Add" && request["kind"] == "resolve" {
                        let asked = request["rows"].as_array().map_or(0, Vec::len);
                        updates.push(format!(
                            r#"{{"type":"QueryUpdated","queryId":{query},"value":{{"named":[{}]}},"logLines":[]}}"#,
                            vec!["null"; asked].join(",")
                        ));
                    }
                    if add["type"] == "Add" && request["kind"] == "rows" {
                        let page = serde_json::from_str(&self.page()).map_err(|e| e.to_string())?;
                        updates.push(format!(
                            r#"{{"type":"QueryUpdated","queryId":{query},"value":{},"logLines":[]}}"#,
                            super::driver::fetched(&page, request)?
                        ));
                    }
                }
                let text = format!(
                    r#"{{"type":"Transition","startVersion":{{"querySet":{},"identity":0,"ts":"{}"}},"endVersion":{{"querySet":{new},"identity":0,"ts":"{}"}},"modifications":[{}]}}"#,
                    frame["baseVersion"].as_u64().unwrap_or(0),
                    super::driver::timestamp(self.version),
                    super::driver::timestamp(self.version + 1),
                    updates.join(",")
                );
                self.version += 1;
                Ok(Some(text))
            }
            _ => Ok(None),
        }
    }
}

/// What a rerun of a hosted watch costs past the same rerun reading the store alone: allocations
/// and store lookups and scans, beside the allocations of one decode of the rows it returns.
struct Rerun {
    blocks: u64,
    operations: u64,
    decode: u64,
    /// The bytes the watch's readback of the written row and its filing of what it heard allocate
    /// (docs/spec/runtime/dispatch.yaml, Readback).
    heard: u64,
}

/// The allocations a rerun of a hosted watch of `rows` rows takes when the device writes one of
/// them, beyond those of the same rerun once the watch reads the store alone, and the allocations
/// of one decode of those rows: what reading the retained result back costs past the run. A second
/// hosted watch, its window short of the row written, keeps the rows for the plain rerun, since a
/// dropped query's pages leave at once (docs/spec/sync/pages.yaml, Held).
fn retained_rerun(pack: &str, dir: &Path, rows: u32, covered: bool) -> Result<Rerun, String> {
    let label = if covered { "covered" } else { "uncovered" };
    let mut driven = Driven::opened(
        pack,
        &dir.join(format!("{label}-{rows}")),
        true,
        &|_| Ok(()),
    )?;
    let mut played = Played {
        socket: 0,
        version: 0,
        rows,
        covered,
        opens: 0,
    };
    let args = watch_args("r", &[("lo", 0.0), ("hi", f64::from(rows))]);
    driven.drive(vec![CoreInput::Watch {
        watch: 1,
        provider: 0,
        request: request(CallKind::Query, "watch:window", &args),
        hosted: true,
    }])?;
    played.answer(&mut driven)?;
    let rerun =
        |driven: &mut Driven, played: &mut Played, body: &str| -> Result<(u64, u64, u64), String> {
            let before = driven.core.store_operations();
            bench_trace::phases::clear();
            let blocks = bump(driven, "r", body)?;
            let heard = bench_trace::phases::take()
                .iter()
                .filter(|(phase, _)| matches!(*phase, "watch readback" | "watch heard"))
                .map(|(_, [_, _, bytes])| bytes)
                .sum();
            let operations = driven.core.store_operations() - before;
            played.answer(driven)?;
            Ok((blocks, operations, heard))
        };
    rerun(&mut driven, &mut played, "0:a")?;
    let hosted = rerun(&mut driven, &mut played, "0:b")?;
    driven.drive(vec![CoreInput::Watch {
        watch: 3,
        provider: 0,
        request: request(
            CallKind::Query,
            "watch:window",
            &watch_args("r", &[("lo", 1.0), ("hi", f64::from(rows))]),
        ),
        hosted: true,
    }])?;
    played.answer(&mut driven)?;
    driven.drive(vec![
        CoreInput::Watch {
            watch: 2,
            provider: 0,
            request: request(CallKind::Query, "watch:window", &args),
            hosted: false,
        },
        CoreInput::Unwatch { watch: 1 },
    ])?;
    rerun(&mut driven, &mut played, "0:c")?;
    let plain = rerun(&mut driven, &mut played, "0:d")?;
    let held: Vec<Value> = (0..rows)
        .map(|at| {
            let mut row = Object::new();
            row.insert(
                "_id",
                Value::String(crate::fixture::minted(
                    "watch",
                    usize::try_from(at).unwrap_or_default(),
                )),
            );
            row.insert("_creationTime", Value::Float64(f64::from(at)));
            row.insert("run", Value::String("r".to_owned()));
            row.insert("n", Value::Float64(f64::from(at)));
            row.insert("body", Value::String(format!("{at}:x")));
            Value::Object(row)
        })
        .collect();
    let bytes = Value::Array(held).encode();
    let (usage, decoded) = HEAP.measure(|| Value::decode(&bytes));
    decoded.map_err(|_| "rows did not decode".to_owned())?;
    Ok(Rerun {
        blocks: hosted.0.saturating_sub(plain.0),
        operations: hosted.1.saturating_sub(plain.1),
        decode: usage.blocks,
        heard: hosted.2,
    })
}

#[expect(clippy::too_many_lines, reason = "one gate after another")]
pub(crate) fn run(args: &[String]) -> ExitCode {
    let Some(pack) = args.first() else {
        eprintln!("usage: bench-core scale device <pack> [dir]");
        return ExitCode::FAILURE;
    };
    bench_trace::phased();
    let dir = args.get(1).map_or_else(
        || std::env::temp_dir().join("device-scale"),
        std::path::PathBuf::from,
    );
    let n = 20;
    let measured = (|| -> Result<bool, String> {
        let (small, large) = (watches(pack, &dir, n)?, watches(pack, &dir, 10 * n)?);
        let mut pass = super::flat(
            "D1",
            "pending watches",
            "allocations per idle turn",
            u64::from(n),
            small,
            large,
        );
        let jobs = 200;
        let (small, large) = (
            system_get(pack, &dir, jobs)?,
            system_get(pack, &dir, 10 * jobs)?,
        );
        pass &= super::flat(
            "D2",
            "system get",
            "allocations per point read",
            u64::from(jobs),
            small,
            large,
        );
        let control = empty_call(pack, &dir)?;
        println!("system get control, a local query reading nothing: {control} allocations");
        pass &= super::within(
            "S15",
            "system get less a query call's own allocations (floor 10, 1.6x)",
            "allocations per point read",
            u64::from(jobs),
            16,
            small.saturating_sub(control),
            large.saturating_sub(control),
        );
        let (small, large) = (
            system_take(pack, &dir, jobs)?,
            system_take(pack, &dir, 10 * jobs)?,
        );
        pass &= super::flat(
            "D3",
            "system take",
            "allocations per take(1)",
            u64::from(jobs),
            small,
            large,
        );
        let (small, large) = (
            system_range(pack, &dir, jobs)?,
            system_range(pack, &dir, 10 * jobs)?,
        );
        pass &= super::flat(
            "D3",
            "system range",
            "allocations per five bounded take(1)",
            u64::from(jobs),
            small,
            large,
        );
        let (small, large) = (
            search_overlay(pack, &dir, 1)?,
            search_overlay(pack, &dir, 10)?,
        );
        pass &= super::linear(
            "D9",
            "search overlay",
            "bytes a staged search stream allocates",
            1,
            small,
            large,
        );
        // The floors are the cost research's of 2026-11-26, corrected past floors.md: a replay
        // reads the push's state row and the replica's admission row under Pushed and Epoch, and
        // a page's call spends its own load and its stamp's and secret's rows beside its run's
        // load. The replay's hold the push's one component call
        // (docs/spec/runtime/limits/transactions.yaml, Replay): its load, 12 ranges, the
        // component's context or the admit, 17, and the replay's and the refusal's settles, 6 each;
        // the admit's 2 documents and 512 bytes read once, and two settle reads, 1 and 256 each.
        // Each ceiling is 1.6x.
        let predicted = kernel::meter_predicted()?;
        for (item, name, unit, ceiling, at) in [
            (
                "D5",
                "replay index ranges (floor 41)",
                "ranges a record",
                66,
                predicted.replay[0],
            ),
            (
                "D5",
                "replay documents read (floor 4)",
                "documents a record",
                6,
                predicted.replay[1],
            ),
            (
                "D5",
                "replay bytes read (floor 1024)",
                "bytes a record",
                1638,
                predicted.replay[2],
            ),
            (
                "D5",
                "replay documents written (floor 2)",
                "documents a record",
                3,
                predicted.replay[3],
            ),
            (
                "D9",
                "page run index ranges reserved (floor 24)",
                "ranges a page",
                38,
                predicted.page[0],
            ),
            (
                "D9",
                "page run documents reserved (floor 2)",
                "documents a page",
                3,
                predicted.page[1],
            ),
            (
                "D9",
                "page run bytes reserved (floor 500)",
                "bytes a page",
                800,
                predicted.page[2],
            ),
        ] {
            pass &= super::within(item, name, unit, 1, ceiling, at, at);
        }
        let (small, large) = (
            page_read(pack, &dir, 20_000)?,
            page_read(pack, &dir, 200_000)?,
        );
        pass &= super::linear(
            "D8",
            "page read",
            "bytes allocated per point read",
            20_000,
            small,
            large,
        );
        let held = small <= 8 * 20_000 && large <= 8 * 200_000;
        println!(
            "{}",
            super::gate(
                "S14",
                "point read bytes allocated (floor 5 copies of the row, 1.6x)",
                "bytes allocated per point read",
                (20_000, 200_000),
                (small, large),
                "<= 8x row",
                held,
            )
        );
        pass &= held;
        Ok(pass
            & retained_laws(pack, &dir)?
            & super::rewritten::run(pack, &dir)?
            & super::slotted::run(pack, &dir)?
            & exchange_laws(pack, &dir, n)?
            & hosted_laws(pack, &dir, n)?
            & waiter_laws(n)
            & watch_laws(pack, &dir, 5 * n)?
            & fan_laws(pack, &dir)?
            & super::runs::run(pack, &dir, u64::from(n))?
            & super::siblings::run(pack, &dir)?
            & super::carried::run(pack, &dir)?
            & super::saved::run(pack, &dir)?
            & super::reopen::run(pack, &dir)?)
    })();
    std::fs::remove_dir_all(&dir).ok();
    match measured {
        Ok(true) => ExitCode::SUCCESS,
        Ok(false) => ExitCode::FAILURE,
        Err(error) => {
            eprintln!("device: {error}");
            ExitCode::FAILURE
        }
    }
}

/// What one turn handed the host as watch answers: the publications, the subscribers they
/// addressed, the answer bytes encoded, the edits carried, and the turn's allocations.
#[derive(Default)]
struct Fanned {
    publishes: u64,
    subscribers: u64,
    bytes: u64,
    edits: u64,
    blocks: u64,
    /// The allocations of the publish phase alone: the diff of the answer and its addressing.
    published: u64,
}

impl Fanned {
    fn count(&mut self, effect: &CoreEffect) {
        if let CoreEffect::Publish {
            subscribers,
            answer,
            edits,
            puts,
            ..
        } = effect
        {
            self.publishes += 1;
            self.subscribers += subscribers.len() as u64;
            if let Some(edits) = edits {
                self.edits += edits.len() as u64;
                self.bytes += carried(edits, puts.as_deref().unwrap_or_default());
            }
            if let Some(CoreAnswer::Returned { value }) = answer {
                self.bytes += value.len() as u64;
            }
        }
    }
}

fn carried(edits: &[WatchEdit], puts: &[u8]) -> u64 {
    let text: usize = edits
        .iter()
        .map(|edit| match edit {
            WatchEdit::Text { put, .. } => put.len(),
            _ => 0,
        })
        .sum();
    (puts.len() + text) as u64
}

/// Runs the core with `inputs` until it idles, counting what it published.
fn fanned(driven: &mut Driven, mut inputs: Vec<CoreInput>) -> Result<Fanned, String> {
    let mut fanned = Fanned::default();
    bench_trace::phases::clear();
    let (usage, ran) = HEAP.measure(|| {
        for _ in 0..10_000 {
            driven.step += 1;
            let reply = driven
                .core
                .run(now(driven.step), std::mem::take(&mut inputs));
            let busy = Reply::decode(&reply, &mut |input| {
                let busy = input.bool()?;
                if input.bool()? {
                    input.f64()?;
                }
                while !input.rest().is_empty() {
                    fanned.count(&CoreEffect::decode(input)?);
                }
                Ok(busy)
            })
            .map_err(|failure| failure.message)?;
            if !busy {
                return Ok(());
            }
        }
        Err("the core never idled".to_owned())
    });
    ran?;
    fanned.blocks = usage.blocks;
    fanned.published = bench_trace::phases::take()
        .iter()
        .filter(|(phase, _)| *phase == "publish")
        .map(|(_, counts)| counts[1])
        .sum();
    Ok(fanned)
}

/// One query watched by `n` subscribers, then a commit that changes one row of its answer: what
/// that commit publishes.
fn fan_commit(pack: &str, dir: &Path, n: u32) -> Result<Fanned, String> {
    let mut driven = Driven::open(pack, &dir.join(format!("fan-{n}")))?;
    driven.call(
        CallKind::Mutation,
        "watch:seed",
        &watch_args("f", &[("count", 20.0), ("bytes", 64.0)]),
    )?;
    let args = watch_args("f", &[("lo", 0.0), ("hi", 20.0)]);
    let subscribers = (1..=n)
        .map(|watch| CoreInput::Watch {
            watch,
            provider: 0,
            request: request(CallKind::Query, "watch:window", &args),
            hosted: false,
        })
        .collect();
    fanned(&mut driven, subscribers)?;
    let mut bump = Object::new();
    bump.insert("run", Value::String("f".to_owned()));
    bump.insert("n", Value::Float64(3.0));
    bump.insert("body", Value::String(format!("3:{}", "y".repeat(62))));
    let call = driven.next_call();
    fanned(
        &mut driven,
        vec![CoreInput::Call {
            call,
            request: request(CallKind::Mutation, "watch:bump", &Value::Object(bump)),
        }],
    )
}

/// The answers handed `subscriber` among what the core published, each `true` when it is a value.
pub(super) fn handed(driven: &Driven, subscriber: u32) -> Vec<bool> {
    driven
        .published
        .iter()
        .flatten()
        .filter(|publication| publication.subscribers.contains(&subscriber))
        .map(|publication| publication.bytes.is_some())
        .collect()
}

/// A subscriber asking for the deployment's copy joins a query `n` subscribers watch from the
/// store, which holds none of its rows: the values it is handed before the deployment's page lands, each the store's answer
/// standing in for that copy (Principle 4). Errs unless the deployment's answer reaches it once
/// its page lands.
fn promoted(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::opened(pack, &dir.join(format!("promoted-{n}")), true, &|_| Ok(()))?;
    let mut played = Played {
        socket: 0,
        version: 0,
        rows: 4,
        covered: false,
        opens: 0,
    };
    let args = watch_args("r", &[("lo", 0.0), ("hi", 4.0)]);
    let subscriber = |watch: u32, hosted: bool| CoreInput::Watch {
        watch,
        provider: 0,
        request: request(CallKind::Query, "watch:window", &args),
        hosted,
    };
    driven.drive((1..=n).map(|watch| subscriber(watch, false)).collect())?;
    played.answer(&mut driven)?;
    let joiner = n + 1;
    driven.published = Some(Vec::new());
    driven.drive(vec![subscriber(joiner, true)])?;
    let stand_ins = handed(&driven, joiner)
        .iter()
        .filter(|value| **value)
        .count();
    driven.published = Some(Vec::new());
    played.answer(&mut driven)?;
    if !handed(&driven, joiner).iter().any(|value| *value) {
        return Err(
            "the deployment's answer never reached the subscriber that asked for it".to_owned(),
        );
    }
    Ok(u64::try_from(stand_ins).unwrap_or(u64::MAX))
}

/// `n` queries each watched by a subscriber reading the store and then joined by one asking for
/// the deployment's copy, both while the install is underway: the watches that never ask the
/// deployment for its copy once routed.
fn routed(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut with = Vec::new();
    for at in 0..n {
        let args = watch_args(&format!("q{at}"), &[("lo", 0.0), ("hi", 4.0)]);
        for (watch, hosted) in [(2 * at + 1, false), (2 * at + 2, true)] {
            with.push(CoreInput::Watch {
                watch,
                provider: 0,
                request: request(CallKind::Query, "watch:window", &args),
                hosted,
            });
        }
    }
    let mut driven = Driven::installing(
        pack,
        &dir.join(format!("routed-{n}")),
        true,
        &|_| Ok(()),
        with,
    )?;
    let mut played = Played {
        socket: 0,
        version: 0,
        rows: 0,
        covered: false,
        opens: 0,
    };
    played.answer(&mut driven)?;
    Ok(u64::from(n).saturating_sub(played.opens))
}

fn departed(pack: &str, dir: &Path, n: u32) -> Result<u64, String> {
    let mut driven = Driven::opened(pack, &dir.join(format!("departed-{n}")), true, &|_| Ok(()))?;
    let mut played = Played {
        socket: 0,
        version: 0,
        rows: 4,
        covered: false,
        opens: 0,
    };
    let call = driven.next_call();
    driven.drive(vec![CoreInput::Attach {
        call,
        worker: "page".to_owned(),
        client: "page".to_owned(),
        generation: 1,
        hosted: false,
        carries: false,
        held: false,
        reset: false,
        carried: Vec::new(),
    }])?;
    let Some(CoreAnswer::Attached { provider, .. }) = driven.settled(call) else {
        return Err("the worker did not attach".to_owned());
    };
    driven.drive(
        (1..=n)
            .map(|watch| CoreInput::Watch {
                watch,
                provider,
                request: request(
                    CallKind::Query,
                    "watch:window",
                    &watch_args(&format!("q{watch}"), &[("lo", 0.0), ("hi", 4.0)]),
                ),
                hosted: true,
            })
            .collect(),
    )?;
    played.answer(&mut driven)?;
    if played.opens != u64::from(n) {
        return Err(format!("{} of {n} watches opened a page", played.opens));
    }
    let left = driven.core.scope_written();
    driven.drive(
        std::iter::once(CoreInput::Gone {
            worker: "page".to_owned(),
        })
        .chain((1..=n).map(|watch| CoreInput::Unwatch { watch }))
        .collect(),
    )?;
    played.answer(&mut driven)?;
    Ok(driven.core.scope_written() - left)
}

/// The work a commit's answers cost as one query's subscribers grow from `n` to `10n`: the core
/// runs the query once and encodes its answer once however many subscribe, so the publications
/// and the answer bytes stay flat, and only the subscribers addressed grow.
fn fan_laws(pack: &str, dir: &Path) -> Result<bool, String> {
    let n = 10;
    let (small, large) = (fan_commit(pack, dir, n)?, fan_commit(pack, dir, 10 * n)?);
    let mut pass = super::flat(
        "W1",
        "watch fan publications",
        "publications per commit",
        u64::from(n),
        small.publishes,
        large.publishes,
    );
    println!(
        "watch fan commit {n} and {} subscribers: {} and {} allocations the mutation, commit, rerun and publish together",
        10 * n,
        small.blocks,
        large.blocks,
    );
    pass &= super::within(
        "B2",
        "watch fan publish phase allocations (floor 20, 1.6x)",
        "allocations per commit, the publish alone",
        u64::from(n),
        32,
        small.published,
        large.published,
    );
    pass &= super::flat(
        "W1",
        "watch fan answer bytes",
        "answer bytes encoded per commit",
        u64::from(n),
        small.bytes,
        large.bytes,
    );
    let (stood, stood_m) = (promoted(pack, dir, n)?, promoted(pack, dir, 10 * n)?);
    pass &= super::none(
        "W2",
        "watch scope stand-ins",
        "store answers handed a joiner asking for the deployment's copy before it lands",
        u64::from(n),
        stood,
        stood_m,
    );
    let (left, left_m) = (departed(pack, dir, n)?, departed(pack, dir, 10 * n)?);
    println!(
        "{}",
        super::gate(
            "W4",
            "watch scope departed: left",
            "subscriptions let leave when the page holding them ends",
            (u64::from(n), u64::from(10 * n)),
            (left, left_m),
            "= n",
            left == u64::from(n) && left_m == u64::from(10 * n),
        )
    );
    pass &= left == u64::from(n) && left_m == u64::from(10 * n);
    let (unasked, unasked_m) = (routed(pack, dir, n)?, routed(pack, dir, 10 * n)?);
    pass &= super::none(
        "W3",
        "watch scope while routing",
        "watches joined for the deployment's copy during an install that never ask for it",
        u64::from(n),
        unasked,
        unasked_m,
    );
    Ok(pass)
}

pub(super) fn remote_options(root: &str) -> Result<binding::RemoteOptions, String> {
    let (folder, file) = pack::Folder::of(root).map_err(|error| error.to_string())?;
    let pack = pack::Installed::open(std::rc::Rc::new(folder), &file, &runtime::ENGINE)
        .map_err(|error| error.to_string())?;
    let manifest = pack.manifest();
    Ok(binding::RemoteOptions {
        url: "http://127.0.0.1:9".to_owned(),
        convex_client_header: None,
        auth_refresh_token_leeway_seconds: None,
        schema_hash: manifest.schema.hex(),
        module_graph_hash: manifest.graph.hex(),
        contract_id: storage::CURRENT_WIRE_CONTRACT_ID.to_owned(),
        label: "Bench".to_owned(),
    })
}
