use std::sync::Arc;
use std::sync::atomic::{AtomicBool, AtomicI64, AtomicU8, AtomicU64, Ordering};

use crate::arena::Arenas;
use crate::error::StorageError;
use crate::guarded::Guarded;
use crate::keyspace::bootstrap::{OUTBOX_KEY, OUTBOX_LEFT_KEY, Synced, carried_key};
use crate::keyspace::names::Names;
use crate::keyspace::{Keys, engine};
use crate::outbox::{Frame, Outbox, Placing, RESERVE, Restored, Restoring, Unplaced};
use crate::types::OriginKind;

#[cfg(feature = "bench")]
mod cuts;
#[cfg(feature = "bench")]
pub use cuts::{Cuts, cuts};

#[cold]
#[optimize(size)]
#[inline(never)]
fn not_run() -> StorageError {
    StorageError::Invariant("keyspace work did not run".to_owned())
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unset() -> StorageError {
    StorageError::Invariant("a write reached a store its setup has not laid out".to_owned())
}

// How far a store stands from its setup (docs/spec/storage/migration.md, Setup): nothing laid
// out, where keyspace work reads and a write is refused; the setup's transaction open, the one
// write an unset store takes; laid out.
const UNSET: u8 = 0;
const SETTING: u8 = 1;
const LAID: u8 = 2;

// The engine's blocks as they lie are held within `CACHE` bytes, evicted by CLOCK, one whose
// reference bit is clear first (`lsm` `Cache`); beside them the engine's memtables, the keys and
// values of the current log and of one frozen while it folds, with some 45 bytes an entry beside
// them, at most three `BACKLOG`s of log between them. The field store caches no decoded
// field: each is decoded for the operation that reads it (`store/fields.rs`, `Residents`).
// Maintenance scales with the backlog and holds its laws at any size: a store of `S` bytes keeps
// `log3(S / BACKLOG) + 1` levels and rewrites each byte once a level, and a commit accrues the
// share of the work owed that its bytes take of the room left before the backlog, so each
// threefold shrink of the backlog costs one more rewrite of each byte; a 200 MB store keeps 4
// levels at 4 MiB, 3 at 8 MiB, and the browser's 48 file handles hold a store of ten levels either
// way. Every budget is a whole number of pages: 64 KiB in WebAssembly, 16 KiB on iOS, 4 or 16 KiB
// on Android.
//
// The browser: linear memory only grows (WebAssembly `Memory.grow`, MDN), so every byte the
// engine ever holds stays the worker's until the page goes, in a renderer the OS reclaims under
// pressure (iOS Safari's WebContent process runs under jetsam). iOS: jetsam ends an app whose
// footprint passes a limit Apple does not publish, far lower for extensions and in the background
// ("Identifying high-memory use with jetsam event reports", "Reducing your app's memory use",
// Apple Developer Documentation). Android: the low-memory killer ends processes by
// `oom_score_adj` under pressure, background and cached first, native heap counted in their PSS,
// and `ActivityManager.getMemoryClass` grants as little as a 16 MiB heap on the smallest devices
// ("Overview of memory management", "Manage your app's memory", Android Developers). On each the
// store is one library inside an application that owns the rest of the memory: a quarter of the
// desktop cache and half its backlog.
cfg_select! {
    any(target_arch = "wasm32", target_os = "ios", target_os = "android") => {
        const BACKLOG: u64 = 4 * 1024 * 1024;
        const CACHE: usize = 8 * 1024 * 1024;
    }
    // Desktop and Node: memory backed by swap or compression, in a process the OS does not end
    // for its footprint; a deeper cache and backlog buy fewer reads and one level less of
    // rewriting.
    _ => {
        const BACKLOG: u64 = 8 * 1024 * 1024;
        const CACHE: usize = 32 * 1024 * 1024;
    }
}

/// Files a store's pool holds, on every host: the browser worker opens as many OPFS sync access
/// handles, enough for a store of ten levels, where `WebKit` refuses one past about 250.
#[cfg(not(target_arch = "wasm32"))]
const SLOTS: usize = 48;

/// The name of the store's engine in its pool, which names no path: a store's pool copied to
/// another path, as a crash image is, opens as the same store.
const STORE: &str = "store";

/// Bytes of engine work one frame of a host's step budget stands for.
pub(crate) const FRAME: u64 = 2048;

/// The store over the log-structured engine: typed keyspace work runs inside the open
/// transaction, or alone in one committed at once.
pub(crate) struct Driver {
    engine: Arc<lsm::Engine>,
    /// The arenas a file's bytes lie in, two files of the same pool beside the engine's.
    arenas: Arenas,
    open: Guarded<Open>,
    names: Guarded<Names>,
    /// The buffers the store's keyspaces build keys in, kept from one operation to the next.
    spare: Guarded<Vec<Vec<u8>>>,
    generation: AtomicI64,
    ended: AtomicBool,
    corrupt: AtomicBool,
    /// Whether a commit returns only once it is durable: a FULL commit.
    full: AtomicBool,
    /// The budget in frames of the step the last commit's wake handed out, until a host takes it:
    /// every commit wakes the machine, so whatever committed, its debt is owed a queued step.
    due: AtomicU64,
    outbox: Guarded<Outbox>,
    synced: Guarded<Synced>,
    setup: AtomicU8,
    #[cfg(feature = "bench")]
    unsynced: AtomicBool,
    fences: AtomicU64,
}

struct Open {
    txn: Option<lsm::Transaction>,
    /// What the open transaction writes to the outbox, before its own commit.
    frames: Vec<Frame>,
    /// The highest creation time and commit sequence the open transaction wrote, which its commit
    /// raises the store's marks to. A refused begin leaves them as the open transaction has them.
    creation_time: f64,
    commit_seq: i64,
}

impl Driver {
    /// Opens the store at `path` under `key` (docs/spec/storage/cipher.md, Key).
    pub(crate) fn open(path: &str, key: &lsm::Key) -> Result<Self, StorageError> {
        let io = Self::io(path)?;
        if path.starts_with(":memory:") {
            return Self::named(&io, Self::name(path), Self::outbox(path, false, key)?, key);
        }
        let proved = lsm::Engine::holds(io.as_ref(), STORE).map_err(engine)?;
        let outbox = Self::outbox(path, proved, key)?;
        Self::named(&io, STORE, outbox, key)
    }

    /// The outbox's four files beside the store at `path`; they lie outside the pool, so nothing
    /// the engine writes can reach them. `proved` is whether the pool holds the store's manifest.
    /// The outbox is sealed under the store's key (docs/spec/storage/outbox.md, Key).
    fn outbox(path: &str, proved: bool, key: &lsm::Key) -> Result<Outbox, StorageError> {
        let files = if path.starts_with(":memory:") {
            let memory = lsm::MemoryIo::new();
            let names = crate::outbox::names(Self::name(path));
            let mut files = Vec::with_capacity(names.len());
            for name in &names {
                files.push(lsm::Io::open(&memory, name).map_err(engine)?);
            }
            Self::four(files)?
        } else {
            Self::outbox_files(path, proved)?
        };
        Outbox::open(files.map(Self::counted), Arc::new(lsm::Cipher::beside(key)))
    }

    cfg_select! {
        target_arch = "wasm32" => {
            fn outbox_files(
                path: &str,
                _proved: bool,
            ) -> Result<[Arc<dyn lsm::File>; 4], StorageError> {
                let names = crate::outbox::names(path);
                let mut files = Vec::with_capacity(names.len());
                for name in &names {
                    files.push(crate::opfs::file(name)?);
                }
                Self::four(files)
            }
        }
        _ => {
            fn outbox_files(
                path: &str,
                proved: bool,
            ) -> Result<[Arc<dyn lsm::File>; 4], StorageError> {
                let files = lsm::FsIo::open(Self::dir(path)).map_err(engine)?;
                let names = crate::outbox::names(Self::name(path));
                let outbox = files
                    .files(&names.each_ref().map(String::as_str))
                    .map_err(engine)?;
                if proved {
                    files.named();
                }
                Self::four(outbox)
            }
        }
    }

    fn four(files: Vec<Arc<dyn lsm::File>>) -> Result<[Arc<dyn lsm::File>; 4], StorageError> {
        files
            .try_into()
            .map_err(|_| StorageError::Invariant("the outbox is four files".to_owned()))
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn dir(path: &str) -> &std::path::Path {
        std::path::Path::new(path)
            .parent()
            .filter(|parent| !parent.as_os_str().is_empty())
            .unwrap_or_else(|| std::path::Path::new("."))
    }

    /// Empties the store's pool at `path`, whatever wrote it, and leaves the outbox beside it:
    /// what a version that cannot read the store does before it opens one empty. The manifest goes
    /// first, as a delete's does, so a wipe cut short leaves a pool that opens empty, never one that
    /// opens on some of what it held.
    pub(crate) fn wipe(path: &str) -> Result<(), StorageError> {
        if path.starts_with(":memory:") {
            return Ok(());
        }
        cfg_select! {
            target_arch = "wasm32" => {
                if let Ok(io) = crate::opfs::pool(path) {
                    lsm::Engine::delete(io.as_ref(), STORE).map_err(engine)?;
                }
                crate::opfs::wipe(path)
            }
            _ => {
                if let Ok(io) = Self::pool(path) {
                    lsm::Engine::delete(io.as_ref(), STORE).map_err(engine)?;
                }
                Self::remove(Self::slots(path))
            }
        }
    }

    #[cfg(not(target_arch = "wasm32"))]
    fn remove(files: impl Iterator<Item = String>) -> Result<(), StorageError> {
        for file in files {
            match std::fs::remove_file(&file) {
                Err(error) if error.kind() != std::io::ErrorKind::NotFound => {
                    return Err(engine(lsm::Error::Io {
                        file,
                        detail: error.to_string(),
                    }));
                }
                _ => {}
            }
        }
        Ok(())
    }

    fn io(path: &str) -> Result<Arc<dyn lsm::Io>, StorageError> {
        let io: Arc<dyn lsm::Io> = if path.starts_with(":memory:") {
            Arc::new(lsm::MemoryIo::new())
        } else {
            cfg_select! {
                target_arch = "wasm32" => crate::opfs::pool(path)?,
                _ => Self::pool(path)?,
            }
        };
        #[cfg(feature = "bench")]
        let io: Arc<dyn lsm::Io> = Arc::new(lsm::counted::Counted::new(io, &crate::FILES));
        Ok(io)
    }

    cfg_select! {
        feature = "bench" => {
            /// An outbox file, its operations counted under the bench.
            fn counted(file: Arc<dyn lsm::File>) -> Arc<dyn lsm::File> {
                lsm::counted::Counted::file(file, lsm::counted::Class::Outbox, &crate::FILES)
            }
        }
        _ => {
            const fn counted(file: Arc<dyn lsm::File>) -> Arc<dyn lsm::File> {
                file
            }
        }
    }

    /// The file pool at `path`, as the browser's: the path itself and `SLOTS - 1` files beside
    /// it, each named `{path}-{n}`, made once and reused, so a fold or merge creates and unlinks
    /// no file. A slot another format wrote, a SQL database among them, refuses the open.
    #[cfg(not(target_arch = "wasm32"))]
    fn pool(path: &str) -> Result<Arc<dyn lsm::Io>, StorageError> {
        let files = lsm::FsIo::open(Self::dir(path)).map_err(engine)?;
        let slots = Self::slots(path).collect::<Vec<_>>();
        let names = slots
            .iter()
            .map(|slot| Self::name(slot))
            .collect::<Vec<_>>();
        let slots = files.files(&names).map_err(engine)?;
        let pool = lsm::PoolIo::open(slots).map_err(|error| match error {
            lsm::Error::Corrupt { .. } => StorageError::Layout(error.to_string()),
            other => engine(other),
        })?;
        // A slot's header is written only after the sync that named every slot of the pool, and
        // slots are made only where none is, which a delete or wipe leaves only after it took the
        // manifest: a pool holding one has every slot named durably.
        if lsm::Engine::holds(&pool, STORE).map_err(engine)? {
            files.named();
        }
        Ok(Arc::new(pool))
    }

    /// The paths of the pool's files: the browser worker registers the same names.
    #[cfg(not(target_arch = "wasm32"))]
    fn slots(path: &str) -> impl Iterator<Item = String> + '_ {
        (0..SLOTS).map(move |slot| {
            if slot == 0 {
                path.to_owned()
            } else {
                format!("{path}-{slot}")
            }
        })
    }

    /// Deletes the store at `path`: the engine's files, the outbox, and a SQL database an earlier
    /// layout left at the path itself with its log and shared memory.
    #[cfg(not(target_arch = "wasm32"))]
    pub(crate) fn delete(path: &str) -> Result<(), StorageError> {
        // The manifest goes first, so a delete cut short leaves a pool that opens empty.
        if let Ok(io) = Self::pool(path) {
            lsm::Engine::delete(io.as_ref(), STORE).map_err(engine)?;
        }
        Self::remove(Self::slots(path).chain(crate::outbox::names(path)))
    }

    /// The store's files are named after the path's last component.
    fn name(path: &str) -> &str {
        path.rsplit(['/', '\\']).next().unwrap_or(path)
    }

    fn named(
        io: &Arc<dyn lsm::Io>,
        name: &str,
        outbox: Outbox,
        key: &lsm::Key,
    ) -> Result<Self, StorageError> {
        // The engine's open frees the slots of files a crash left before the arenas take theirs.
        let opened = lsm::Engine::open_with(Arc::clone(io), name, Self::options(), key).map_err(
            |error| match error {
                lsm::Error::Corrupt { .. } => StorageError::IncompatibleStore(error.to_string()),
                other => engine(other),
            },
        )?;
        let arenas = Arenas::open(io.as_ref(), name, opened.cipher()).map_err(engine)?;
        Ok(Self {
            engine: Arc::new(opened),
            arenas,
            open: Guarded::new(Open {
                txn: None,
                frames: Vec::new(),
                creation_time: 0.0,
                commit_seq: 0,
            }),
            names: Guarded::new(Names::default()),
            spare: Guarded::new(Vec::new()),
            generation: AtomicI64::new(0),
            ended: AtomicBool::new(false),
            corrupt: AtomicBool::new(false),
            full: AtomicBool::new(false),
            due: AtomicU64::new(0),
            outbox: Guarded::new(outbox),
            synced: Guarded::new(Synced::default()),
            setup: AtomicU8::new(UNSET),
            #[cfg(feature = "bench")]
            unsynced: AtomicBool::new(false),
            fences: AtomicU64::new(0),
        })
    }

    /// The engine's memory budgets on this host ([`BACKLOG`], [`CACHE`]).
    fn options() -> lsm::Options {
        lsm::Options {
            backlog: BACKLOG,
            cache: CACHE,
            reserved: 2,
            filtered: crate::keyspace::documents::filtered,
            ..lsm::Options::default()
        }
    }

    /// Entries the engine's scans stepped onto so far, deletions included.
    #[cfg(feature = "bench")]
    pub(crate) fn steps(&self) -> u64 {
        self.engine.steps()
    }

    /// The commits the engine attempted since it opened.
    #[cfg(feature = "bench")]
    pub(crate) fn commits(&self) -> Result<u64, StorageError> {
        self.engine.version().map_err(|error| self.failed(error))
    }

    /// Bytes the engine holds in memory: its memtables, its block cache and its segments' tables.
    #[cfg(feature = "bench")]
    pub(crate) fn held(&self) -> Result<[u64; 3], StorageError> {
        self.engine.resident().map_err(|error| self.failed(error))
    }

    #[cfg(feature = "bench")]
    pub(crate) fn logs(&self) -> Result<[u64; 2], StorageError> {
        self.engine.logs().map_err(|error| self.failed(error))
    }

    /// The key buffers kept between operations, and the bytes they hold.
    #[cfg(feature = "bench")]
    pub(crate) fn spared(&self) -> (u64, u64) {
        let spare = self.spare.lock();
        (
            spare.len() as u64,
            spare.iter().map(|bytes| bytes.capacity() as u64).sum(),
        )
    }

    /// What reads cost the engine so far.
    pub(crate) fn counters(&self) -> lsm::Counters {
        self.engine.counters()
    }

    pub(crate) fn generation(&self) -> i64 {
        self.generation.load(Ordering::Acquire)
    }

    pub(crate) fn generation_write(&self, generation: i64) {
        self.generation.store(generation, Ordering::Release);
    }

    /// Asks the engine's maintenance machine whether the host should run a step, and the
    /// arenas when it does not: the step's budget in frames, or nothing. The arenas hand out one
    /// step at a time, as the engine does, while something may want cleaning or cleaning is
    /// under way.
    pub(crate) fn wake(&self, wake: lsm::Wake) -> Result<Option<u64>, StorageError> {
        self.live()?;
        let next = self
            .engine
            .maintenance()
            .wake(wake)
            .map_err(|error| self.failed(error))?;
        if let lsm::Next::Step { budget } = next {
            return Ok(Some((budget as u64).div_ceil(FRAME).max(1)));
        }
        if self.outbox.lock().reserving() {
            return Ok(Some((RESERVE as u64).div_ceil(FRAME)));
        }
        let mut cleaning = self.arenas.cleaning.lock();
        if !cleaning.due() || (cleaning.stepping && wake == lsm::Wake::Commit) {
            return Ok(None);
        }
        cleaning.stepping = true;
        Ok(Some((lsm::STEP as u64).div_ceil(FRAME).max(1)))
    }

    /// The arenas a file's bytes lie in.
    pub(crate) const fn arenas(&self) -> &Arenas {
        &self.arenas
    }

    /// Wakes the machine after a commit, keeping the step it hands out for a host to take. A
    /// wake that fails leaves the engine's error to the next call.
    fn owe(&self) {
        if let Ok(Some(frames)) = self.wake(lsm::Wake::Commit) {
            self.due.store(frames, Ordering::Release);
        }
    }

    /// The step the last commits' wakes handed out, taken once: its budget in frames, or 0.
    pub(crate) fn due(&self) -> u64 {
        self.due.swap(0, Ordering::AcqRel)
    }

    /// [`Self::due`], left for a host to take.
    pub(crate) fn owed(&self) -> u64 {
        self.due.load(Ordering::Acquire)
    }

    /// One bounded step of at most about `frames` frames of fold and merge work, after the
    /// outbox's zeros when it calls for them; answers the frames done and the frames of work
    /// still under way or called for.
    pub(crate) fn step(&self, frames: u64) -> Result<(u64, u64), StorageError> {
        self.live()?;
        let reserved = self.outbox.lock().reserve()?.div_ceil(FRAME);
        let budget = usize::try_from(frames.saturating_mul(FRAME)).unwrap_or(usize::MAX);
        let step = self
            .engine
            .maintenance()
            .step(budget)
            .map_err(|error| self.failed(error))?;
        Ok((
            (step.work as u64).div_ceil(FRAME) + reserved,
            step.remaining.div_ceil(FRAME),
        ))
    }

    /// Makes every later commit durable before it returns (FULL), or not (NORMAL).
    pub(crate) fn synchronous(&self, full: bool) {
        self.full.store(full, Ordering::Release);
    }

    fn durable(&self) -> bool {
        self.full.load(Ordering::Acquire)
    }

    pub(crate) fn wal_fence_write(&self) -> Result<(), StorageError> {
        self.fence(false)
    }

    /// Makes every commit durable, the outbox's frames before the log's, and with `ordered` the
    /// writes the caller ordered on other files. Every file but the log is only ordered and the
    /// log's one sync makes them all durable: on Apple one flush of the device's cache, not one
    /// a file (docs/spec/storage/durability.md, Fence).
    pub(crate) fn fence(&self, ordered: bool) -> Result<(), StorageError> {
        self.live()?;
        if self.transaction_active() {
            return Err(StorageError::Invariant(
                "WAL durability fence requires no active transaction".into(),
            ));
        }
        let ordered = self
            .outbox
            .lock()
            .order()
            .map_err(|error| self.outbox_failed(error))?
            || ordered;
        self.outbox_record()?;
        self.engine
            .flush(ordered)
            .map_err(|error| self.failed(error))?;
        #[cfg(feature = "bench")]
        self.unsynced.store(false, Ordering::Release);
        self.fences.fetch_add(1, Ordering::Release);
        Ok(())
    }

    pub(crate) fn fences(&self) -> u64 {
        self.fences.load(Ordering::Acquire)
    }

    /// docs/spec/storage/outbox.md, Stale: called after the outbox's order, before the log's sync.
    fn outbox_record(&self) -> Result<(), StorageError> {
        let (epoch, end) = self.outbox.lock().position();
        let position = Synced { epoch, end };
        if !self.writable() || *self.synced.lock() == position {
            return Ok(());
        }
        self.keys(&mut |keys| {
            keys.bootstrap_write(OUTBOX_KEY, &position.encode());
            Ok(())
        })?;
        *self.synced.lock() = position;
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Stale and Key: settles each call the open read behind the
    /// position a `bootstrapped` store recorded, then writes an outbox of an earlier format
    /// again in this one, those calls left out.
    pub(crate) fn outbox_trust(&self, bootstrapped: bool) -> Result<(), StorageError> {
        let settled = if bootstrapped {
            self.outbox_stale()?
        } else {
            None
        };
        self.outbox_leave(bootstrapped)?;
        let upgraded = self
            .outbox
            .lock()
            .upgrade(settled.as_deref().unwrap_or_default())?;
        let rejoined = self.outbox_rejoin(bootstrapped)?;
        let Some(settled) = settled else {
            return if rejoined { self.fence(false) } else { Ok(()) };
        };
        if !upgraded && !settled.is_empty() {
            self.outbox_write(&[Frame::Settled(settled)], false, &mut Unplaced)?;
        }
        self.fence(false)
    }

    /// docs/spec/storage/outbox.md, Left: once an open leaves a file of calls, keeps the position
    /// the store recorded for it, which a rejoin compares its reading with (Stale).
    fn outbox_leave(&self, bootstrapped: bool) -> Result<(), StorageError> {
        if !self.outbox.lock().leaving() || !self.writable() {
            return Ok(());
        }
        self.keys(&mut |keys| {
            match keys.bootstrap_read(OUTBOX_KEY)?.filter(|_| bootstrapped) {
                Some(recorded) => keys.bootstrap_write(OUTBOX_LEFT_KEY, &recorded),
                None => keys.bootstrap_delete(OUTBOX_LEFT_KEY),
            }
            Ok(())
        })
    }

    /// docs/spec/storage/outbox.md, Left and Stale: rejoins the calls of a left file of calls a
    /// reopen read whole, each one it holds live behind the position recorded for it settled
    /// once its partition was carried and the store holds no push of it. Answers whether it ran.
    fn outbox_rejoin(&self, bootstrapped: bool) -> Result<bool, StorageError> {
        if !self.outbox.lock().rejoining() {
            return Ok(false);
        }
        let recorded = if bootstrapped {
            self.keys(&mut |keys| keys.bootstrap_read(OUTBOX_LEFT_KEY))?
                .as_deref()
                .and_then(Synced::decode)
        } else {
            None
        };
        let behind = self
            .outbox
            .lock()
            .behind(recorded.map(|recorded| (recorded.epoch, recorded.end)));
        let settled = self.keys(&mut |keys| {
            let mut settled = Vec::new();
            for (id, identity) in &behind {
                if keys.bootstrap_read(&carried_key(identity))?.is_some()
                    && !keys.origin_live(
                        identity,
                        OriginKind::PushEnvelope as i64,
                        id.as_bytes(),
                    )?
                {
                    settled.push(id.clone());
                }
            }
            Ok(settled)
        })?;
        self.outbox.lock().rejoin(&settled)?;
        if self.writable() {
            self.keys(&mut |keys| {
                keys.bootstrap_delete(OUTBOX_LEFT_KEY);
                Ok(())
            })?;
        }
        Ok(true)
    }

    /// docs/spec/storage/outbox.md, Stale: the live calls to settle once the open read the outbox
    /// behind the position the store recorded; `None` when it did not.
    fn outbox_stale(&self) -> Result<Option<Vec<String>>, StorageError> {
        let Some(recorded) = self.keys(&mut |keys| keys.bootstrap_read(OUTBOX_KEY))? else {
            return Ok(None);
        };
        let recorded = Synced::decode(&recorded).ok_or_else(|| {
            StorageError::IncompatibleStore("the outbox's synced position is corrupt".to_owned())
        })?;
        *self.synced.lock() = recorded;
        let (epoch, end) = self.outbox.lock().position();
        if (Synced { epoch, end }) >= recorded {
            return Ok(None);
        }
        let calls = self.outbox.lock().calls()?;
        self.keys(&mut |keys| {
            let mut settled = Vec::new();
            for (id, identity) in &calls {
                if keys.bootstrap_read(&carried_key(identity))?.is_some()
                    && !keys.origin_live(
                        identity,
                        OriginKind::PushEnvelope as i64,
                        id.as_bytes(),
                    )?
                {
                    settled.push(id.clone());
                }
            }
            Ok(Some(settled))
        })
    }

    fn live(&self) -> Result<(), StorageError> {
        if self.ended.load(Ordering::Acquire) {
            return Err(StorageError::Ended);
        }
        Ok(())
    }

    /// An engine error, ending the instance when the engine ended (a failed sync, not a
    /// withdrawn write) or found its bytes corrupt (docs/spec/storage/end.md, Corrupt).
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    pub(crate) fn failed(&self, error: lsm::Error) -> StorageError {
        if matches!(
            error,
            lsm::Error::Indeterminate | lsm::Error::Ended | lsm::Error::Closing
        ) {
            self.ended.store(true, Ordering::Release);
        }
        self.found(engine(error))
    }

    /// docs/spec/storage/end.md, Corrupt.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn found(&self, error: StorageError) -> StorageError {
        if matches!(error, StorageError::Engine(lsm::Error::Corrupt { .. })) {
            self.corrupt.store(true, Ordering::Release);
            self.ended.store(true, Ordering::Release);
        }
        error
    }

    pub(crate) fn corrupt(&self) -> bool {
        self.corrupt.load(Ordering::Acquire)
    }

    /// One unit of the engine's close: the first captures the target and syncs the log to it, each
    /// after it is one bounded step of the fold and the merges under way. Answers whether the
    /// engine has closed.
    pub(crate) fn close_step(&self, durable: bool) -> Result<bool, StorageError> {
        {
            let mut open = self.open.lock();
            open.txn = None;
            open.frames.clear();
            self.names.lock().rollback();
        }
        self.live()?;
        if !durable {
            return self
                .engine
                .discard()
                .map(|()| true)
                .map_err(|error| self.failed(error));
        }
        let maintenance = self.engine.maintenance();
        let phase = maintenance
            .read()
            .map_err(|error| self.failed(error))?
            .phase;
        match phase {
            lsm::Phase::Open => {
                if self
                    .outbox
                    .lock()
                    .order()
                    .map_err(|error| self.outbox_failed(error))?
                {
                    self.outbox_record()?;
                    self.engine
                        .flush(true)
                        .map_err(|error| self.failed(error))?;
                }
                maintenance
                    .close()
                    .map(|_| false)
                    .map_err(|error| self.failed(error))
            }
            lsm::Phase::Closing { .. } => {
                maintenance
                    .step(lsm::STEP)
                    .map_err(|error| self.failed(error))?;
                Ok(maintenance
                    .read()
                    .map_err(|error| self.failed(error))?
                    .phase
                    == lsm::Phase::Closed)
            }
            lsm::Phase::Closed => Ok(true),
        }
    }

    pub(crate) fn ended(&self) -> bool {
        self.ended.load(Ordering::Acquire)
    }

    pub(crate) fn end(&self) {
        self.ended.store(true, Ordering::Release);
    }

    /// The store holds its bootstrap layout.
    pub(crate) fn laid(&self) {
        self.setup.store(LAID, Ordering::Release);
    }

    /// Begins the setup's transaction, which lays an unset store out once it commits.
    pub(crate) fn begin_setup(&self) -> Result<(), StorageError> {
        self.begin_with(true)
    }

    fn writable(&self) -> bool {
        self.setup.load(Ordering::Acquire) != UNSET
    }

    /// Ends the setup's transaction: committed, the store is laid out; else it stands unset.
    fn set_up(&self, committed: bool) {
        let to = if committed { LAID } else { UNSET };
        #[expect(
            clippy::unused_result_ok,
            reason = "only a setup underway moves; any other state stays as it is"
        )]
        self.setup
            .compare_exchange(SETTING, to, Ordering::AcqRel, Ordering::Acquire)
            .ok();
    }

    pub(crate) fn transaction_active(&self) -> bool {
        self.open.lock().txn.is_some()
    }

    pub(crate) fn creation_time_note(&self, value: f64) {
        let mut open = self.open.lock();
        if value > open.creation_time {
            open.creation_time = value;
        }
    }

    pub(crate) fn commit_seq_note(&self, value: i64) {
        let mut open = self.open.lock();
        if value > open.commit_seq {
            open.commit_seq = value;
        }
    }

    pub(crate) fn pending(&self) -> (f64, i64) {
        let open = self.open.lock();
        (open.creation_time, open.commit_seq)
    }

    pub(crate) fn begin(&self) -> Result<(), StorageError> {
        self.begin_with(false)
    }

    fn begin_with(&self, setup: bool) -> Result<(), StorageError> {
        self.live()?;
        let mut open = self.open.lock();
        if open.txn.is_some() {
            return Err(StorageError::Invariant(
                "cannot start a transaction within a transaction".into(),
            ));
        }
        open.txn = Some(self.engine.transaction());
        open.creation_time = 0.0;
        open.commit_seq = 0;
        if setup {
            #[expect(
                clippy::unused_result_ok,
                reason = "only an unset store starts its setup; any other state stays as it is"
            )]
            self.setup
                .compare_exchange(UNSET, SETTING, Ordering::AcqRel, Ordering::Acquire)
                .ok();
        }
        Ok(())
    }

    pub(crate) fn commit(&self) -> Result<(), StorageError> {
        self.live()?;
        let mut open = self.open.lock();
        let staged = open.txn.take().ok_or_else(|| {
            StorageError::Invariant("cannot commit - no transaction is active".into())
        })?;
        let frames = std::mem::take(&mut open.frames);
        if !self.writable() && staged.staged() {
            self.names.lock().rollback();
            return Err(unset());
        }
        // The outbox takes the transaction's calls before the log does, and every fence orders
        // it before the log's sync, so a write the log holds durably the outbox holds too.
        let mut staged = staged;
        let settles = self.writable()
            && frames
                .iter()
                .any(|frame| matches!(frame, Frame::Settled(_)));
        let wrote = staged.staged() || settles;
        let at = match self.outbox_commit(&mut staged, &frames, wrote) {
            Ok(at) => at,
            Err(error) => {
                self.names.lock().rollback();
                self.set_up(false);
                return Err(error);
            }
        };
        let wrote = !frames.is_empty();
        drop(frames);
        if settles {
            self.outbox_settled(&mut staged);
        }
        if let Err(error) = staged.commit(self.durable()) {
            self.names.lock().rollback();
            self.set_up(false);
            return Err(self.withdrawn(wrote, at, error));
        }
        self.names.lock().commit();
        self.set_up(true);
        #[cfg(feature = "bench")]
        if wrote && !self.durable() {
            self.unsynced.store(true, Ordering::Release);
        }
        if wrote {
            self.owe();
        }
        Ok(())
    }

    pub(crate) fn rollback(&self) -> Result<(), StorageError> {
        self.live()?;
        let mut open = self.open.lock();
        open.frames.clear();
        if open.txn.take().is_none() {
            return Err(StorageError::Invariant(
                "cannot rollback - no transaction is active".into(),
            ));
        }
        self.names.lock().rollback();
        self.set_up(false);
        Ok(())
    }

    /// Stages `frame` for the outbox: in the open transaction, written just before it commits,
    /// or at once outside one. A frame that settles or binds joins the one staged before it.
    pub(crate) fn outbox_stage(&self, frame: Frame) -> Result<(), StorageError> {
        let mut open = self.open.lock();
        if open.txn.is_none() {
            drop(open);
            return self
                .outbox_write(std::slice::from_ref(&frame), false, &mut Unplaced)
                .map(|_| ());
        }
        match (open.frames.last_mut(), frame) {
            (Some(Frame::Settled(ids)), Frame::Settled(more)) => ids.extend(more),
            (
                Some(Frame::Bound { identity, pairs }),
                Frame::Bound {
                    identity: next,
                    pairs: more,
                },
            ) if *identity == next => pairs.extend(more),
            (_, frame) => open.frames.push(frame),
        }
        Ok(())
    }

    /// Runs a step of a keep on the outbox: what it writes the caller's [`Self::fence`] makes
    /// durable.
    pub(crate) fn outbox_keep(
        &self,
        work: &mut dyn FnMut(&mut Outbox) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        self.live()?;
        work(&mut self.outbox.lock()).map_err(|error| self.outbox_failed(error))
    }

    /// docs/spec/storage/outbox.md, Kept
    pub(crate) fn outbox_keeping(
        &self,
        items: &mut dyn FnMut() -> Result<usize, StorageError>,
    ) -> Result<usize, StorageError> {
        let kept = self
            .outbox_keep(&mut Outbox::keep_begin)
            .and_then(|()| items())
            .and_then(|kept| {
                self.outbox_keep(&mut Outbox::keep_end)?;
                self.fence(false)?;
                Ok(kept)
            });
        if kept.is_err() && self.outbox.lock().unkeep() {
            #[expect(
                clippy::unused_result_ok,
                reason = "the keep's own failure is returned; the index before it still waits, and \
                    the next outbox write writes it"
            )]
            self.outbox_write(&[], false, &mut Unplaced).ok();
        }
        kept
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn outbox_restoring(
        &self,
        identity: &str,
        work: Restoring<'_>,
    ) -> Result<Restored, StorageError> {
        self.outbox_keep(&mut |outbox| outbox.unleft(identity))?;
        self.outbox_land()?;
        let Some(mut items) = self.outbox_read(&mut |outbox| outbox.items(identity)) else {
            return Ok(Restored::default());
        };
        let latest = self.outbox_read(&mut |outbox| outbox.latest(identity))?;
        let mut held = Vec::new();
        let written = work(&mut items, &latest, &mut held);
        let damaged = items.damaged();
        let shelved = if held.is_empty() {
            Ok(())
        } else {
            self.fence(false)
                .and_then(|()| self.outbox_shelve(identity, &held))
        };
        let written = written?;
        shelved.map(|()| Restored { written, damaged })
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn outbox_shelve(
        &self,
        identity: &str,
        restored: &[(u64, u64)],
    ) -> Result<(), StorageError> {
        if restored.is_empty() {
            return Ok(());
        }
        self.outbox.lock().shelve(identity, restored);
        self.outbox_write(&[], false, &mut Unplaced)?;
        self.outbox
            .lock()
            .tidy()
            .map_err(|error| self.outbox_failed(error))
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn outbox_land(&self) -> Result<(), StorageError> {
        if self.outbox.lock().naming() {
            self.outbox_write(&[], false, &mut Unplaced)?;
        }
        Ok(())
    }

    /// Runs `work` on the outbox as it stands.
    pub(crate) fn outbox_read<T>(&self, work: &mut dyn FnMut(&mut Outbox) -> T) -> T {
        work(&mut self.outbox.lock())
    }

    fn outbox_commit(
        &self,
        staged: &mut lsm::Transaction,
        frames: &[Frame],
        logged: bool,
    ) -> Result<u64, StorageError> {
        if !frames
            .iter()
            .any(|frame| matches!(frame, Frame::Call { .. }))
        {
            return self.outbox_write(frames, logged, &mut Unplaced);
        }
        let spare = std::mem::take(&mut *self.spare.lock());
        let mut keys = Keys::new(
            staged,
            &self.names,
            self.generation(),
            self.writable(),
            spare,
        );
        let at = self.outbox_write(frames, logged, &mut keys);
        *self.spare.lock() = keys.spare();
        at
    }

    /// Appends `frames`, made durable in a FULL store: only ordered when `logged`, a commit
    /// whose log frame's sync follows and makes them durable with it. Answers where they begin.
    fn outbox_write(
        &self,
        frames: &[Frame],
        logged: bool,
        placing: &mut dyn Placing,
    ) -> Result<u64, StorageError> {
        #[cfg(feature = "bench")]
        self.ahead();
        let mut outbox = self.outbox.lock();
        let naming = outbox.naming();
        let at = outbox
            .append(frames, placing)
            .map_err(|error| self.outbox_failed(error))?;
        if !naming && (frames.is_empty() || !self.durable()) {
            return Ok(at);
        }
        let durable = if logged && !naming {
            outbox.order().map(|_| ())
        } else {
            outbox.sync()
        };
        durable
            .map(|()| at)
            .map_err(|error| self.outbox_failed(outbox.retract(at).err().unwrap_or(error)))
    }

    #[cfg(feature = "bench")]
    fn ahead(&self) {
        if self.unsynced.load(Ordering::Acquire) {
            let named = self.outbox.lock().naming_restored();
            crate::AHEAD.fetch_add(named as u64, Ordering::Relaxed);
        }
    }

    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn outbox_failed(&self, error: StorageError) -> StorageError {
        if matches!(error, StorageError::CommitIndeterminate(_)) {
            self.ended.store(true, Ordering::Release);
        }
        error
    }

    /// docs/spec/storage/outbox.md, Stale.
    fn outbox_settled(&self, staged: &mut lsm::Transaction) {
        let (epoch, end) = self.outbox.lock().position();
        let position = Synced { epoch, end };
        let spare = std::mem::take(&mut *self.spare.lock());
        let mut keys = Keys::new(
            staged,
            &self.names,
            self.generation(),
            self.writable(),
            spare,
        );
        keys.bootstrap_write(OUTBOX_KEY, &position.encode());
        keys.names_flush();
        *self.spare.lock() = keys.spare();
        *self.synced.lock() = position;
    }

    /// docs/spec/storage/outbox.md, Order: the frames a failed commit wrote from `at` on.
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    fn withdrawn(&self, wrote: bool, at: u64, error: lsm::Error) -> StorageError {
        if !wrote {
            return self.failed(error);
        }
        let retracted = self.outbox.lock().retract(at);
        self.ended.store(true, Ordering::Release);
        match retracted {
            Ok(()) => self.failed(error),
            Err(_) => self.failed(lsm::Error::Indeterminate),
        }
    }

    /// Runs `work` on the store's keyspaces in the open transaction, or in one committed when
    /// it succeeds. `work` must not reach the driver again.
    pub(crate) fn keys<T>(
        &self,
        work: &mut dyn FnMut(&mut Keys<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let mut out = None;
        self.keys_run(&mut |keys| {
            out = Some(work(keys)?);
            Ok(())
        })?;
        out.ok_or_else(not_run)
    }

    fn keys_run(
        &self,
        work: &mut dyn FnMut(&mut Keys<'_>) -> Result<(), StorageError>,
    ) -> Result<(), StorageError> {
        self.live()?;
        let mut open = self.open.lock();
        let generation = self.generation();
        let writable = self.writable();
        let spare = std::mem::take(&mut *self.spare.lock());
        if let Some(txn) = &mut open.txn {
            let mut keys = Keys::new(txn, &self.names, generation, writable, spare);
            let done = work(&mut keys);
            keys.names_flush();
            *self.spare.lock() = keys.spare();
            return done.map_err(|error| self.found(error));
        }
        let mut alone = self.engine.transaction();
        let mut keys = Keys::new(&mut alone, &self.names, generation, writable, spare);
        let done = work(&mut keys);
        keys.names_flush();
        *self.spare.lock() = keys.spare();
        let wrote = alone.staged();
        let done = done.and_then(|()| {
            if wrote && !writable {
                return Err(unset());
            }
            if wrote && self.durable() {
                self.outbox
                    .lock()
                    .order()
                    .map_err(|error| self.outbox_failed(error))?;
            }
            Ok(())
        });
        let committed = done.and_then(|()| {
            alone
                .commit(self.durable())
                .map_err(|error| self.failed(error))
        });
        match committed {
            Ok(()) => {
                self.names.lock().commit();
                if wrote {
                    self.owe();
                }
            }
            Err(_) => self.names.lock().rollback(),
        }
        committed.map_err(|error| self.found(error))
    }

    /// The engine's current version, pinned: every read of the snapshot answers that one state,
    /// on any thread, without the store's lock or the open transaction's.
    pub(crate) fn snapshot(&self) -> Result<lsm::Transaction, StorageError> {
        self.live()?;
        self.engine.snapshot().map_err(|error| self.failed(error))
    }

    /// Runs `work`, which only reads, on the store's keyspaces in `snapshot`.
    pub(crate) fn snapshot_keys<T>(
        &self,
        snapshot: &mut lsm::Transaction,
        work: &mut dyn FnMut(&mut Keys<'_>) -> Result<T, StorageError>,
    ) -> Result<T, StorageError> {
        let spare = std::mem::take(&mut *self.spare.lock());
        let mut keys = Keys::reading(snapshot, &self.names, self.generation(), spare);
        let out = work(&mut keys);
        *self.spare.lock() = keys.spare();
        let out = out.map_err(|error| self.found(error))?;
        if snapshot.staged() {
            return Err(StorageError::Invariant(
                "a snapshot read staged a write".to_owned(),
            ));
        }
        Ok(out)
    }
}

/// What one fence costs after a commit that wrote a row and a call (docs/spec/storage/
/// durability.md, Fence): the syncs (each a flush of the device's cache on Apple) and the orders
/// its files took, every class together. With `ordered`, the caller ordered a file of its own
/// first, as an arena's cleaning does.
#[cfg(feature = "bench")]
pub fn fenced(ordered: bool) -> Result<(u64, u64), StorageError> {
    let path = ":memory:fenced";
    let driver = Driver::open(path, &lsm::bench_key())?;
    driver.begin_setup()?;
    if let Some(txn) = driver.open.lock().txn.as_mut() {
        txn.write(b"fenced".to_vec(), vec![1]);
    }
    driver.outbox_stage(Frame::Call {
        id: "fenced".to_owned(),
        identity: "probe".to_owned(),
        path: "probe:write".to_owned(),
        args: "{}".to_owned(),
        inserts: Vec::new(),
        images: Vec::new(),
        receipt: None,
    })?;
    driver.commit()?;
    let before = crate::FILES.read();
    driver.fence(ordered)?;
    let after = crate::FILES.read();
    Ok(before
        .iter()
        .zip(after)
        .fold((0, 0), |(syncs, orders), (before, after)| {
            let done = after.since(*before);
            (syncs + done.syncs, orders + done.orders)
        }))
}

/// Armed, every write fails, or with `growing` one past the file's size, landing all but a byte.
#[cfg(feature = "bench")]
struct Failing {
    io: Arc<lsm::MemoryIo>,
    armed: Arc<AtomicBool>,
    growing: bool,
}

#[cfg(feature = "bench")]
impl lsm::Io for Failing {
    fn open(&self, name: &str) -> Result<Arc<dyn lsm::File>, lsm::Error> {
        Ok(Arc::new(FailingFile {
            file: lsm::Io::open(self.io.as_ref(), name)?,
            failing: Arc::clone(&self.armed),
            growing: self.growing,
        }))
    }

    fn delete(&self, name: &str) -> Result<(), lsm::Error> {
        self.io.delete(name)
    }

    fn has(&self, name: &str) -> Result<bool, lsm::Error> {
        self.io.has(name)
    }

    fn names(&self) -> Result<Vec<String>, lsm::Error> {
        self.io.names()
    }
}

#[cfg(feature = "bench")]
struct FailingFile {
    file: Arc<dyn lsm::File>,
    failing: Arc<AtomicBool>,
    growing: bool,
}

#[cfg(feature = "bench")]
impl lsm::File for FailingFile {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, lsm::Error> {
        self.file.read(at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), lsm::Error> {
        if self.failing.load(Ordering::Acquire) {
            if self.growing {
                if at + bytes.len() as u64 <= self.file.size()? {
                    return self.file.write(at, bytes);
                }
                if let Some((_, landed)) = bytes.split_last() {
                    self.file.write(at, landed)?;
                }
            }
            return Err(lsm::Error::Io {
                file: "log".to_owned(),
                detail: "an input/output error".to_owned(),
            });
        }
        self.file.write(at, bytes)
    }

    fn sync(&self) -> Result<(), lsm::Error> {
        self.file.sync()
    }

    fn order(&self) -> Result<(), lsm::Error> {
        self.file.order()
    }

    fn size(&self) -> Result<u64, lsm::Error> {
        self.file.size()
    }

    fn truncate(&self, size: u64) -> Result<(), lsm::Error> {
        self.file.truncate(size)
    }
}

/// docs/spec/storage/outbox.md, Order: the calls live at reopen after their settlement's log write
/// failed, and whether the instance ended.
#[cfg(feature = "bench")]
pub fn withdrawn(calls: usize) -> Result<(usize, bool), StorageError> {
    let memory = lsm::MemoryIo::new();
    let names = crate::outbox::names("withdrawn");
    let files = || -> Result<[Arc<dyn lsm::File>; 4], StorageError> {
        Ok([
            lsm::Io::open(&memory, &names[0]).map_err(engine)?,
            lsm::Io::open(&memory, &names[1]).map_err(engine)?,
            lsm::Io::open(&memory, &names[2]).map_err(engine)?,
            lsm::Io::open(&memory, &names[3]).map_err(engine)?,
        ])
    };
    let failing = Arc::new(AtomicBool::new(false));
    let io: Arc<dyn lsm::Io> = Arc::new(Failing {
        io: Arc::new(lsm::MemoryIo::new()),
        armed: Arc::clone(&failing),
        growing: false,
    });
    let driver = Driver::named(
        &io,
        "withdrawn",
        Outbox::open(files()?, crate::outbox::keyed())?,
        &lsm::bench_key(),
    )?;
    let write = |key: &str| {
        if let Some(txn) = driver.open.lock().txn.as_mut() {
            txn.write(key.as_bytes().to_vec(), vec![1]);
        }
    };
    driver.begin_setup()?;
    write("setup");
    driver.commit()?;
    let ids: Vec<String> = (0..calls).map(|at| format!("call{at}")).collect();
    for id in &ids {
        driver.begin()?;
        write(id);
        driver.outbox_stage(Frame::Call {
            id: id.clone(),
            identity: "probe".to_owned(),
            path: "probe:write".to_owned(),
            args: "{}".to_owned(),
            inserts: Vec::new(),
            images: Vec::new(),
            receipt: None,
        })?;
        driver.commit()?;
    }
    failing.store(true, Ordering::Release);
    driver.begin()?;
    write("settlement");
    driver.outbox_stage(Frame::Settled(ids.clone()))?;
    if driver.commit().is_ok() {
        return Err(StorageError::Invariant(
            "the probe's failing log took a commit".to_owned(),
        ));
    }
    let ended = driver.ended();
    drop(driver);
    let mut outbox = Outbox::open(files()?, crate::outbox::keyed())?;
    let live = ids
        .iter()
        .filter(|id| outbox.holds(id).unwrap_or(false))
        .count();
    Ok((live, ended))
}

/// docs/spec/storage/outbox.md, Stale: writes the outbox beside the store at `path`, sealed under
/// `key`, again as format 7 with every `settled` frame torn; answers the frames dropped.
#[cfg(feature = "bench")]
pub fn unsettled(path: &str, key: [u8; 32]) -> Result<u64, StorageError> {
    let cipher = Arc::new(lsm::Cipher::beside(&lsm::Key::new(key, [0; 32])));
    crate::outbox::unsettle(Driver::outbox_files(path, false)?, cipher)
}

#[cfg(feature = "bench")]
pub struct Filled {
    pub lost: usize,
    pub doubled: usize,
    pub split: usize,
    pub answered: (usize, usize, usize),
    pub ended: bool,
    pub served: bool,
}

/// docs/spec/storage/outbox.md, Withdrawn and Order: commits on a filling disk until the instance
/// ends, reopened full and once space returns, each answer checked against the log and outbox.
#[cfg(feature = "bench")]
pub fn filled(calls: usize) -> Result<Filled, StorageError> {
    let memory = Arc::new(lsm::MemoryIo::new());
    let full = Arc::new(AtomicBool::new(false));
    let open = || -> Result<Driver, StorageError> {
        let io: Arc<dyn lsm::Io> = Arc::new(Failing {
            io: Arc::clone(&memory),
            armed: Arc::clone(&full),
            growing: true,
        });
        let names = crate::outbox::names("filled");
        let files = [
            io.open(&names[0]).map_err(engine)?,
            io.open(&names[1]).map_err(engine)?,
            io.open(&names[2]).map_err(engine)?,
            io.open(&names[3]).map_err(engine)?,
        ];
        Driver::named(
            &io,
            "filled",
            Outbox::open(files, crate::outbox::keyed())?,
            &lsm::bench_key(),
        )
    };
    let commit = |driver: &Driver, id: &str, bytes: usize| -> Result<(), StorageError> {
        driver.begin()?;
        if let Some(txn) = driver.open.lock().txn.as_mut() {
            txn.write(id.as_bytes().to_vec(), vec![1; bytes]);
        }
        driver.outbox_stage(Frame::Call {
            id: id.to_owned(),
            identity: "probe".to_owned(),
            path: "probe:write".to_owned(),
            args: "{}".to_owned(),
            inserts: Vec::new(),
            images: Vec::new(),
            receipt: None,
        })?;
        driver.commit()
    };
    let driver = open()?;
    driver.begin_setup()?;
    if let Some(txn) = driver.open.lock().txn.as_mut() {
        txn.write(b"setup".to_vec(), vec![1]);
    }
    driver.commit()?;
    let mut answers: Vec<(String, Option<&'static str>)> = Vec::new();
    for at in 0..calls {
        let id = format!("call{at}");
        commit(&driver, &id, 1024)?;
        answers.push((id, None));
    }
    full.store(true, Ordering::Release);
    let mut answered = (0, 0, 0);
    for at in 0..64 {
        if driver.ended() {
            break;
        }
        let id = format!("late{at}");
        let code = commit(&driver, &id, 4096).err().map(|error| error.code());
        match code {
            None => answered.0 += 1,
            Some("EMBEDDED_COMMIT_INDETERMINATE") => answered.2 += 1,
            Some(_) => answered.1 += 1,
        }
        answers.push((id, code));
    }
    let ended = driver.ended();
    drop(driver);
    let served = open().is_ok();
    full.store(false, Ordering::Release);
    let driver = open()?;
    driver.begin()?;
    let (mut lost, mut doubled, mut split) = (0, 0, 0);
    for (id, code) in &answers {
        let live = driver.outbox_read(&mut |outbox| outbox.holds(id))?;
        let held = match driver.open.lock().txn.as_ref() {
            Some(txn) => txn.read(id.as_bytes()).map_err(engine)?.is_some(),
            None => false,
        };
        match code {
            None => lost += usize::from(!(live && held)),
            Some("EMBEDDED_COMMIT_INDETERMINATE") => split += usize::from(live != held),
            Some(_) => doubled += usize::from(live || held),
        }
    }
    Ok(Filled {
        lost,
        doubled,
        split,
        answered,
        ended,
        served,
    })
}
