//! The core as a host drives it, which every scale row plays against: `Driven` installs a pack,
//! feeds the core its inputs and collects what it published and settled, with a deployment
//! configured that never answers unless the row plays one (`heavy.rs`'s `Socket`, `landed.rs`).

use std::collections::{BTreeMap, BTreeSet};
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, mpsc};

use binding::{
    CallKind, CallRequest, CoreAnswer, CoreEffect, CoreInput, Reply, Reported, Stand, WatchEdit,
};
use kernel::{Core, Time};
use value::{Object, Value};

use super::driver::SIGNED_OUT;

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
    slow: Slow,
}

/// How the harness syncs a fence the core hands it (docs/spec/runtime/host.yaml, Synced).
#[derive(Default)]
enum Synced {
    /// On the sync thread, which wakes the harness once it returns.
    #[default]
    Thread,
    /// Held unsynced while the sync thread is slow ([`Driven::slow`]).
    Held(Vec<storage::Fence>),
    /// In the core's turn, as the addon's host syncs (docs/spec/runtime/addon.yaml, Synced).
    Inline,
}

type Slow = Arc<std::sync::Mutex<Synced>>;

impl kernel::Syncer for Counted {
    fn sync(&self, fence: storage::Fence) {
        let inline = match self.slow.lock().as_deref_mut() {
            Ok(Synced::Held(held)) => {
                held.push(fence);
                return;
            }
            Ok(Synced::Inline) => true,
            Ok(Synced::Thread) | Err(_) => false,
        };
        if inline {
            fence.sync();
            return;
        }
        self.handed.fetch_add(1, Ordering::AcqRel);
        self.thread.sync(fence);
    }
}

pub(super) struct Driven {
    pub(super) core: Core,
    /// docs/spec/runtime/host.yaml, Synced: the fences handed to the sync thread, its wakes, and
    /// how many of them the harness took.
    handed: Arc<AtomicU64>,
    slow: Slow,
    woken: mpsc::Receiver<()>,
    taken: u64,
    pub(super) step: u32,
    /// The time the core's last reply asked to be woken at, if it asked (docs/spec/runtime/kernel.yaml,
    /// Woken).
    pub(super) wake: Option<f64>,
    /// The step the core was last handed its socket's open or a frame at, which its silence
    /// deadline counts from (docs/spec/sync/remote.yaml, Clocked).
    pub(super) listened: u32,
    call: u32,
    answers: Vec<(u32, CoreAnswer)>,
    /// The sockets the core asked for and the frames it sent, kept only for a gate that plays the
    /// deployment (`plays`), so no other gate counts them.
    pub(super) wire: Vec<CoreEffect>,
    plays: bool,
    /// The publications the core released, each with the subscribers it named, kept only for a
    /// gate that reads them.
    pub(super) published: Option<Vec<Publication>>,
    /// How many of `published` a gate already read: none for a fresh core.
    pub(super) read: usize,
    /// Each open watch's function and arguments, and the provider it was made as, where it was.
    pub(super) watched: BTreeMap<u32, (Option<u32>, String, Vec<u8>)>,
    /// The token reads, closes, ticks, moves, statuses, ends and traces the core answered with,
    /// kept only for a gate that reads them.
    pub(super) heard: Option<Vec<CoreEffect>>,
    /// The rows the page answers the core landed staged, as its ticks count them.
    pub(super) staged: u64,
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
    /// Whether the clients this device answers apply each landing as it is handed to them, and the
    /// last they told the core they applied (docs/spec/runtime/kernel.yaml, Acked).
    pub(super) applies: bool,
    /// The clients that tell the core what they applied: each a watch was made for.
    pub(super) clients: BTreeSet<u32>,
    told: Option<i64>,
    /// The clients whose end the core asked its host to tell (docs/spec/runtime/tabs.yaml, Carried).
    pub(super) attended: BTreeSet<String>,
    /// The admissions of a named token source the core reported, in order, each its provider and
    /// the token its host last answered that provider's read with, where it authenticated
    /// (docs/spec/runtime/kernel.yaml, Admitted).
    pub(super) identities: Vec<(u32, Option<String>)>,
    /// Whether the core last told each provider's client that another account's provider holds the
    /// session (docs/spec/runtime/kernel.yaml, Admitted; docs/spec/sync/status.yaml, Paused).
    pub(super) accounts: BTreeMap<u32, bool>,
    /// The provider each token read the core asked and its host has not answered names.
    asked: BTreeMap<u32, u32>,
    /// The token the host last answered each provider's read with.
    tokens: BTreeMap<u32, Option<String>>,
    /// The providers whose source the host last set to none: signed out, so the host answers each
    /// of their token reads with no token (docs/spec/runtime/kernel.yaml, Admitted).
    pub(super) sourceless: BTreeSet<u32>,
    /// The sources the core reported signed out and the host has not set or cleared since.
    given: BTreeSet<u32>,
    /// Whether the core said its store ended for good (docs/spec/runtime/calls.yaml, Ended).
    pub(super) ended: bool,
    /// The idle answers the core gave owing maintenance a wake would pay, counted only for a gate
    /// that reads them (docs/spec/storage/maintenance.md, Unit).
    pub(super) unpaid: Option<u64>,
    /// Each call settled and what the core had published for every watch as it settled, kept
    /// only for a gate that reads them.
    pub(super) settles: Option<Vec<Settlement>>,
    /// The length of `published` at the end of each release that published any, a `landed` effect
    /// or the reply's end closing it, kept only for a gate that reads them
    /// (docs/spec/queries/watches.yaml, Landed, Transition).
    pub(super) turns: Option<Vec<usize>>,
    /// The length of `published` as the core emptied its store, the first time since it was last
    /// taken, noted only where `turns` are kept.
    pub(super) emptied: Option<usize>,
    /// Whether the core's watches read the deployment's copy after each turn, kept only for a
    /// gate that reads them (docs/spec/runtime/dispatch.yaml, Reach).
    pub(super) reaches: Option<Vec<bool>>,
    /// The store it opened, and the root its install placed, which [`Self::reopen`] opens again.
    db: String,
    root: Option<String>,
    /// The host it runs on, which it answers slots from for a gate that does not collect
    /// `peered`.
    host: Host,
    /// The host's answers the core's next turn takes: its slot reads, fills, empties and marker
    /// writes.
    owed: Vec<CoreInput<'static>>,
    /// An input the host hands the core once it ran that many more turns.
    pub(super) later: Option<(u32, CoreInput<'static>)>,
    /// The store's entries each turn read or passed over, and wrote, by the turn, kept only for a
    /// gate that reads them.
    pub(super) touched: Option<Vec<(u32, [u64; 2])>>,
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
    /// The harness's turn that carried the settle, and the sync-thread fences taken before it
    /// (docs/spec/runtime/host.yaml, Synced).
    pub(super) step: u32,
    pub(super) synced: u64,
    /// How many publications the core had made before it (docs/spec/queries/watches.yaml, Landed).
    pub(super) published: usize,
}

pub(super) struct Publication {
    pub(super) watch: u32,
    pub(super) subscribers: Vec<u32>,
    pub(super) answer: Option<CoreAnswer>,
    pub(super) bytes: Option<u64>,
    /// The number the subscribers owe a `shown` of, once they show it
    /// (docs/spec/queries/watches.yaml, Urls).
    pub(super) owed: Option<u32>,
    /// How many of the core's `identities` it had reported as it published this.
    pub(super) identity: usize,
    /// Each subscriber's watch made as a provider, as it stood when this was published: that
    /// provider, the watch's function and its arguments.
    pub(super) recipients: Vec<(u32, String, Vec<u8>)>,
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

    /// The host answers the slot reads it collected since the relaunch, and each one after as it is
    /// asked: a relaunched core runs no mutation before (docs/spec/runtime/kernel.yaml, Slotted).
    pub(super) fn unlocked(&mut self) -> Result<(), String> {
        for effect in self.peered.take().into_iter().flatten() {
            answer(effect, &mut self.host.slots, &mut self.owed);
        }
        self.drive(Vec::new())
    }

    /// A second core over the store copied to `db` while this one was closed, as a backup restored
    /// on another device holds it (docs/spec/mutations/admission.yaml, Clone).
    pub(super) fn copy(&self, db: &Path) -> Result<Self, String> {
        let root = self.root.clone().ok_or("a core that installed no root")?;
        Self::relaunched(
            Host::default(),
            &db.to_string_lossy(),
            (self.plays, self.step),
            root,
            true,
        )
    }

    /// The store's layout made unreadable before a close, as a format its next open cannot read
    /// (docs/spec/storage/outbox.md, Recovery).
    pub(super) fn unlaid(&self) -> Result<(), String> {
        self.core.unlaid().map_err(|error| error.to_string())
    }

    /// The store holds a pin its keys cannot read, so their next load fails
    /// (docs/spec/sync/sealer.yaml, Stood).
    pub(super) fn unpinned(&self) -> Result<(), String> {
        self.core.unpinned().map_err(|error| error.to_string())
    }

    /// The store's engine ended `Corrupt`, as bytes a checksum refuses end it: the core empties
    /// the store with no keep and reopens it in place (docs/spec/storage/end.md, Corrupt;
    /// docs/spec/storage/outbox.md, Kept).
    pub(super) fn corrupted(&self) {
        self.core.corrupted();
    }

    /// A byte of the oldest base the outbox holds rots (docs/spec/storage/outbox.md, Rot).
    pub(super) fn rotted(&self) -> Result<bool, String> {
        self.core.rotted().map_err(|error| error.to_string())
    }

    /// The host lets the store's lease go at its background edge, the store left open
    /// (docs/spec/storage/owner.yaml, Suspended).
    pub(super) fn suspend(&mut self) -> Result<(), String> {
        self.core.suspend().map_err(|error| error.to_string())
    }

    /// The host takes the lease again at its foreground edge.
    pub(super) fn resume(&mut self) -> Result<(), String> {
        self.core.resume().map_err(|error| error.to_string())
    }

    /// The store's next durable sync fails, as a disk that cannot flush answers.
    pub(super) fn unsynced(&self) {
        self.core.unsynced();
    }

    /// The store's outbox meets `fault` at its next sync or commit (docs/spec/storage/end.md, Sync).
    pub(super) fn fail_sync(&self, fault: storage::outbox::Fault) {
        self.core.fail_sync(fault);
    }

    /// What the fault [`Self::fail_sync`] armed did once a sync met it, whether the disk kept any
    /// frame laid since the last sync whole and lost or rotted any; this disarms it.
    pub(super) fn faulted(&self) -> Option<(bool, bool)> {
        let fault = self.core.fault();
        self.core.fail_sync(storage::outbox::Fault::Sound);
        match fault {
            storage::outbox::Fault::Met { kept, lost } => Some((kept, lost)),
            _ => None,
        }
    }

    /// The host's sync thread holds every fence handed to it from now on, unsynced, so the frames
    /// laid after the last one it synced pile up (docs/spec/runtime/host.yaml, Synced).
    pub(super) fn slow(&self) {
        if let Ok(mut slow) = self.slow.lock()
            && !matches!(*slow, Synced::Held(_))
        {
            *slow = Synced::Held(Vec::new());
        }
    }

    /// The host syncs each fence in the core's turn from here on.
    pub(super) fn inline(&self) {
        if let Ok(mut slow) = self.slow.lock() {
            *slow = Synced::Inline;
        }
    }

    /// The disk fails the fences the slow sync thread held, so none of them returns, and the
    /// thread syncs again.
    pub(super) fn unslow(&self) {
        if let Ok(mut slow) = self.slow.lock() {
            *slow = Synced::Thread;
        }
    }

    /// As [`Self::relaunch_between`], the core ended with no close, as a host's crash or a power
    /// cut ends it, so its store keeps its marker (docs/spec/storage/durability.md, Marker).
    pub(super) fn relaunch_crashed(self, online: bool) -> Result<Self, String> {
        self.relaunch_cut(online, &|_| Ok(()))
    }

    /// As [`Self::relaunch_crashed`], `between` handed the store's path once the core is gone and
    /// before the fresh one opens it: a power cut leaves what the disk held.
    pub(super) fn relaunch_cut(
        self,
        online: bool,
        between: &dyn Fn(&Path) -> Result<(), String>,
    ) -> Result<Self, String> {
        let root = self.root.clone().ok_or("a core that installed no root")?;
        self.core.crash();
        let (db, plays, step) = (self.db.clone(), self.plays, self.step);
        let host = self.ended();
        between(Path::new(&db))?;
        Self::relaunched(host, &db, (plays, step), root, online)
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

    /// A core over the store another build's process left in `dir`, `pack` placed beside it: opened
    /// offline at `step`, past every turn that process took.
    pub(super) fn over(pack: &str, dir: &Path, step: u32) -> Result<Self, String> {
        let placed = placing(pack, None, &dir.join("pack"))?;
        let db = dir.join("device.db").to_string_lossy().into_owned();
        Self::relaunched(Host::default(), &db, (true, step), placed.root, true)
    }

    /// A core opened as [`Self::open`] opens it, its host holding the slot reads it hears in
    /// `peered`, unanswered (docs/spec/runtime/kernel.yaml, Slotted).
    pub(super) fn unslotted(pack: &str, path: &Path) -> Result<Self, String> {
        let (mut driven, root) = Self::prepared(pack, None, path, false, &|_| Ok(()))?;
        driven.peered = Some(Vec::new());
        driven.started(root, Vec::new())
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
        let slow = Slow::default();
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
                slow: Arc::clone(&slow),
            }),
        )
        .map_err(|error| error.to_string())?;
        Ok(Self {
            core,
            handed,
            slow,
            woken,
            taken: 0,
            step,
            wake: None,
            listened: 0,
            call: 0,
            answers: Vec::new(),
            wire: Vec::new(),
            plays,
            published: None,
            read: 0,
            watched: BTreeMap::new(),
            sourceless: BTreeSet::new(),
            given: BTreeSet::new(),
            heard: None,
            staged: 0,
            peered: None,
            others: None,
            held: BTreeMap::new(),
            refused: BTreeMap::new(),
            logged: BTreeMap::new(),
            landed: None,
            applies: true,
            clients: BTreeSet::new(),
            told: None,
            attended: BTreeSet::new(),
            identities: Vec::new(),
            accounts: BTreeMap::new(),
            asked: BTreeMap::new(),
            tokens: BTreeMap::new(),
            ended: false,
            unpaid: None,
            settles: None,
            turns: None,
            emptied: None,
            reaches: None,
            db: db.to_owned(),
            root: None,
            host,
            owed: Vec::new(),
            later: None,
            touched: None,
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

    /// The last call number [`Self::next_call`] handed out.
    pub(super) const fn last_call(&self) -> u32 {
        self.call
    }

    pub(super) const fn next_call(&mut self) -> u32 {
        self.call += 1;
        self.call
    }

    /// How many admissions of a named token source the core reported.
    pub(super) const fn identified(&self) -> usize {
        self.identities.len()
    }

    /// Whether the core reported `provider`'s source signed out since it was last set.
    pub(super) fn given_up(&self, provider: u32) -> bool {
        self.given.contains(&provider)
    }

    /// The device with clients that stand at the first landing they are handed, a call they made
    /// waiting on the core's take ever since (docs/spec/queries/watches.yaml, Taken).
    pub(super) const fn late(mut self) -> Self {
        self.applies = false;
        self
    }

    /// What each client tells the core before its next input, where it applied another landing.
    fn applied(&mut self) -> Vec<CoreInput<'static>> {
        let (Some(landed), true) = (self.landed, self.applies && self.landed != self.told) else {
            return Vec::new();
        };
        self.told = self.landed;
        self.clients
            .iter()
            .map(|provider| CoreInput::Applied {
                provider: *provider,
                landed,
            })
            .collect()
    }

    /// Hands the core `inputs`, then runs it until it idles.
    pub(super) fn drive(&mut self, mut inputs: Vec<CoreInput>) -> Result<(), String> {
        inputs.splice(0..0, self.applied());
        for _ in 0..10_000 {
            self.step += 1;
            if inputs
                .iter()
                .any(|input| matches!(input, CoreInput::Connected { .. } | CoreInput::Frame { .. }))
            {
                self.listened = self.step;
            }
            inputs.extend(std::mem::take(&mut self.owed));
            match &mut self.later {
                Some((0, _)) => inputs.extend(self.later.take().map(|(_, input)| input)),
                Some((turns, _)) => *turns -= 1,
                None => {}
            }
            for input in &inputs {
                match input {
                    CoreInput::Auth {
                        provider, source, ..
                    } => {
                        self.given.remove(provider);
                        if *source {
                            self.sourceless.remove(provider);
                        } else {
                            self.sourceless.insert(*provider);
                        }
                    }
                    CoreInput::Watch {
                        watch,
                        provider,
                        request,
                        ..
                    } => {
                        self.clients.insert(*provider);
                        let made = match request.stand {
                            Stand::Provider { provider } => Some(provider),
                            Stand::Any | Stand::Partition { .. } => None,
                        };
                        self.watched
                            .insert(*watch, (made, request.name.clone(), request.args.clone()));
                    }
                    CoreInput::Unwatch { watch } => {
                        self.watched.remove(watch);
                    }
                    CoreInput::Token { op, token, .. } => {
                        if let Some(provider) = self.asked.remove(op) {
                            self.tokens.insert(provider, token.clone());
                        }
                    }
                    _ => {}
                }
            }
            let empties = self.core.empties();
            if self.touched.is_some() {
                lsm::counted::TOUCHED.record();
            }
            let reply = self.core.run(now(self.step), std::mem::take(&mut inputs));
            if let Some(touched) = &mut self.touched {
                let mut turn = [0, 0];
                for (touch, _) in lsm::counted::TOUCHED.take() {
                    turn[usize::from(touch == lsm::counted::Touch::Write)] += 1;
                }
                touched.push((self.step, turn));
            }
            if self.turns.is_some() && self.core.empties() != empties {
                let published = self.published.as_ref().map_or(0, Vec::len);
                self.emptied.get_or_insert(published);
            }
            if let Some(reaches) = &mut self.reaches {
                reaches.push(self.core.connected());
            }
            bench_trace::phases::enter("harness read");
            let busy = self.read(&reply)?;
            bench_trace::phases::leave();
            let owing = !busy
                && self.unpaid.is_some()
                && self
                    .core
                    .store_unpaid()
                    .map_err(|error| error.to_string())?;
            if owing && let Some(unpaid) = &mut self.unpaid {
                *unpaid += 1;
            }
            if !busy && self.owed.is_empty() && !self.settle() {
                return Ok(());
            }
        }
        Err("the core never idled".to_owned())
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
        let staged = &mut self.staged;
        let peered = &mut self.peered;
        let others = &mut self.others;
        let attended = &mut self.attended;
        let held = &mut self.held;
        let refused = &mut self.refused;
        let logged = &mut self.logged;
        let landed = &mut self.landed;
        let identities = &mut self.identities;
        let accounts = &mut self.accounts;
        let given = &mut self.given;
        let watched = &self.watched;
        let (asked, tokens) = (&mut self.asked, &self.tokens);
        let ended = &mut self.ended;
        let settles = &mut self.settles;
        let turns = &mut self.turns;
        let wake = &mut self.wake;
        let mut publishing = false;
        let slots = &mut self.host.slots;
        let owed = &mut self.owed;
        let plays = self.plays;
        let (step, synced) = (self.step, self.taken);
        Reply::decode(reply, &mut |input| {
            let busy = input.bool()?;
            *wake = if input.bool()? {
                Some(input.f64()?)
            } else {
                None
            };
            while !input.rest().is_empty() {
                match CoreEffect::decode(input)? {
                    CoreEffect::Settle { call, answer } => {
                        if let Some(settles) = settles.as_mut() {
                            settles.push(Settlement {
                                call,
                                step,
                                synced,
                                published: published.as_ref().map_or(0, Vec::len),
                            });
                        }
                        answers.push((call, answer));
                    }
                    CoreEffect::Log { provider, .. } => {
                        *logged.entry(provider).or_default() += 1;
                    }
                    CoreEffect::Identity {
                        provider,
                        reported: Reported::Account { waits },
                    } => {
                        accounts.insert(provider, waits);
                    }
                    CoreEffect::Identity {
                        provider,
                        reported: Reported::Signed { authenticated },
                    } => {
                        if !authenticated {
                            given.insert(provider);
                        }
                        identities.push((
                            provider,
                            tokens
                                .get(&provider)
                                .cloned()
                                .flatten()
                                .filter(|_| authenticated),
                        ));
                    }
                    CoreEffect::Attend { client } => {
                        attended.insert(client);
                    }
                    CoreEffect::Landed { at } => {
                        *landed = Some(at);
                        if publishing && let Some(turns) = turns.as_mut() {
                            turns.push(published.as_ref().map_or(0, Vec::len));
                        }
                        publishing = false;
                    }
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
                    | CoreEffect::Upload { .. }
                    | CoreEffect::Download { .. }
                    | CoreEffect::Close { .. }
                    | CoreEffect::Tick { .. }
                    | CoreEffect::Moved { .. }
                    | CoreEffect::Status { .. }
                    | CoreEffect::Ended { .. }
                    | CoreEffect::Terminal { .. }
                    | CoreEffect::Keys { .. }
                    | CoreEffect::Span { .. }
                    | CoreEffect::Trace { .. }) => {
                        *ended |= matches!(effect, CoreEffect::Ended { .. });
                        if let CoreEffect::Auth { op, provider, .. } = effect {
                            asked.insert(op, provider);
                        }
                        if let CoreEffect::Tick { tick } = &effect {
                            *staged += u64::from(tick.pull_changes_applied);
                        }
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
                        owed,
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
                            let recipients = subscribers
                                .iter()
                                .filter_map(|subscriber| {
                                    let (made, name, args) = watched.get(subscriber)?;
                                    Some(((*made)?, name.clone(), args.clone()))
                                })
                                .collect();
                            published.push(Publication {
                                watch,
                                subscribers,
                                recipients,
                                answer,
                                bytes,
                                owed,
                                identity: identities.len(),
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
                turns.push(published.as_ref().map_or(0, Vec::len));
            }
            Ok(busy)
        })
        .map_err(|failure| failure.message)
    }

    /// The host's download `op` answered `bytes`, appended as one response body.
    pub(super) fn fetched(&mut self, op: u32, bytes: &[u8]) -> Result<(), String> {
        self.core
            .append(now(self.step), op, bytes)
            .map_err(|error| error.to_string())
    }

    /// The bytes a POST of the upload `op` sends, `size` its content length: read chunk by chunk as
    /// a host reads them, each after its `storage::CHUNK_ROOM` bytes of nonce space
    /// (docs/spec/runtime/host.yaml, Chunked).
    pub(super) fn posted(&mut self, op: u32, size: usize) -> Result<Vec<u8>, String> {
        let mut bytes = Vec::with_capacity(size);
        let mut piece = Vec::new();
        let mut index = 0;
        while bytes.len() < size {
            let read = self
                .core
                .transfer(now(self.step), op, index, &mut piece)
                .map_err(|error| error.to_string())?;
            let chunk = piece.get(storage::CHUNK_ROOM..).unwrap_or_default();
            if !read || chunk.is_empty() {
                return Err(format!("upload {op} left the store"));
            }
            bytes.extend_from_slice(chunk);
            index += 1;
        }
        bytes.truncate(size);
        Ok(bytes)
    }

    /// The host's POST of `bytes` to `url`, an upload URL its core minted: staged under the URL's
    /// token, appended a lent chunk at a time and written as a `_storage` file of the id the host
    /// mints, which it answers (docs/spec/runtime/client.yaml, Uploaded; files/storage.yaml, Url).
    pub(super) fn uploaded(
        &mut self,
        url: &str,
        bytes: &[u8],
        content_type: &str,
    ) -> Result<String, String> {
        const PATH: &str = "/__convex_embedded/upload/";
        let token = url
            .split_once(PATH)
            .map(|(_, token)| token.to_owned())
            .ok_or_else(|| format!("{url} is no upload URL of this core"))?;
        let call = self.next_call();
        self.drive(vec![CoreInput::Stage {
            call,
            url: Some(token),
        }])?;
        let Some(CoreAnswer::Transfer {
            transfer: Some(binding::Transfer { op, chunk, .. }),
        }) = self.settled(call)
        else {
            return Err("the core lent no stage for the upload".to_owned());
        };
        let piece = usize::try_from(chunk).unwrap_or(usize::MAX).max(1);
        for part in bytes.chunks(piece) {
            self.core
                .append(now(self.step), op, part)
                .map_err(|error| error.to_string())?;
        }
        let mut bits = [0; 16];
        bits.copy_from_slice(
            &<sha2::Sha256 as sha2::Digest>::digest(url.as_bytes()).as_slice()[..16],
        );
        let storage_id = value::Minted {
            table: "_storage",
            bits,
        }
        .text();
        let time = now(self.step).now_ms();
        let call = self.next_call();
        self.drive(vec![CoreInput::Write {
            call,
            op,
            input: binding::FileStoreInput {
                storage_id: storage_id.clone(),
                content_type: Some(content_type.to_owned()),
                sha256: None,
                created_time: time,
                updated_time: time,
            },
        }])?;
        match self.settled(call) {
            Some(CoreAnswer::Written { .. }) => Ok(storage_id),
            Some(CoreAnswer::Failed { failure } | CoreAnswer::Threw { failure }) => {
                Err(format!("the upload failed: {}", failure.message))
            }
            _ => Err("the core wrote no file for the upload".to_owned()),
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

    /// The host starts replication against the deployment its root names, or stops it.
    pub(super) fn replicate(&mut self, started: bool) -> Result<(), String> {
        let call = self.next_call();
        let input = if started {
            let root = self
                .root
                .as_deref()
                .ok_or("a core that installed no root")?;
            CoreInput::Start {
                call,
                options: remote_options(root)?,
            }
        } else {
            CoreInput::Stop { call }
        };
        self.drive(vec![input])
    }

    /// What the core answered `call`, once it settled.
    /// Every answer settled since the last take, by call.
    pub(super) fn answered(&mut self) -> std::collections::BTreeMap<u32, CoreAnswer> {
        std::mem::take(&mut self.answers).into_iter().collect()
    }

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

/// Opens' seeds counted from `opens`, past every open another process made over a store this one
/// opens.
pub(crate) fn entropy_past(opens: u64) {
    OPENS.store(opens, Ordering::Relaxed);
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

pub(super) fn id(note: Value) -> Value {
    let mut args = Object::new();
    args.insert("id", note);
    Value::Object(args)
}

pub(super) fn watch_args(run: &str, fields: &[(&str, f64)]) -> Value {
    let mut args = Object::new();
    args.insert("run", Value::String(run.to_owned()));
    for (name, number) in fields {
        args.insert(*name, Value::Float64(*number));
    }
    Value::Object(args)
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
