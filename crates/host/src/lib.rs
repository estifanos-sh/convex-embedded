//! The one host loop every native platform drives its core with
//! (`docs/spec/principles.yaml`, Events).
//!
//! A host crate, not a core one: it owns the serial thread the core runs on and the one inbox
//! (`mpsc`) every event reaches that thread through. Each pass takes the events queued, answers
//! the store's calls among them, hands the inputs among them to one `Core::run` already decoded,
//! and passes the effects the turn released to the platform's [`Performer`]. A `Busy` core runs
//! again at once; an idle one waits for the next event or the instant its earliest clock names,
//! the one timer this thread keeps. A frame's reader waits until the core took that socket's
//! frame. A panic ends the pass it happened in, and the store answers `EMBEDDED_INVARIANT` from
//! then on.
//!
//! Each ABI a platform links is a module behind its own feature, a thin shim over [`Host`]:
//! `abi::c` (`abi-c`) and `abi::jni` (`abi-jni`).
//!
//! A platform names its store by the number its open answered. The number is never reused, and
//! the store's inbox is let go of once its thread has closed the store, so a completion that
//! outlives its store (a socket's reader, a transfer finishing late) is refused as closed rather
//! than reaching freed memory or another store.
//!
//! Architecture: `docs/content/architecture/crates/host.md`.

#[cfg(feature = "abi-c")]
pub mod abi;

/// The iOS and Android libraries' allocator (docs/spec/storage/arenas.md, Regions), set by
/// `tools/build.ts` on the library alone (`--cfg regions`), since a bench linking this crate
/// installs its counting allocator over the same regions.
#[cfg(regions)]
#[global_allocator]
static REGIONS: value::region::Regions = value::region::Regions::new();
mod answer;
mod clock;
#[cfg(feature = "endpoint")]
pub mod endpoint;
#[cfg(feature = "abi-c")]
mod hold;
mod once;
#[cfg(feature = "endpoint")]
mod peer;
mod performer;
mod runner;
#[cfg(feature = "diagnostics")]
pub mod tally;

use std::collections::BTreeMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::mpsc::{self, Sender};
use std::sync::{Arc, Mutex, PoisonError, RwLock};

use binding::{CoreInput, Failure, Mode, Reply};
use kernel::Core;

pub use answer::Answer;
pub use kernel::Placed;
pub use once::Once;
pub use performer::{Performer, Turn};

use crate::clock::Clock;
use crate::runner::{Event, Runner, Wait, closed};

/// What settles once, from whichever thread answers: dropped unsent, it settles closed.
pub type Settled<T> = Once<Result<T, Failure>>;

/// The inbox of each open store's thread, by the number its host is named by. A platform's
/// callback may name a store after it closed, so a name must be checkable after its store is gone:
/// the lookup is the price of freeing a closed store. Only an open and a close write it.
static INBOXES: RwLock<BTreeMap<u64, Inbox>> = RwLock::new(BTreeMap::new());

/// A store's inbox, the waker of the poll its thread waits in, and the number its next call or
/// watch is given.
struct Inbox {
    events: Sender<Event>,
    waker: Arc<mio::Waker>,
    numbered: AtomicU32,
}

impl Inbox {
    /// Queues `event` and wakes the thread: the event back when the thread has let go of its end.
    fn send(&self, event: Event) -> Result<(), Event> {
        self.events.send(event).map_err(|refused| refused.0)?;
        #[expect(
            clippy::unused_result_ok,
            reason = "a wake fails only once the poll is gone, when the thread has ended and the event answers closed with its inbox"
        )]
        self.waker.wake().ok();
        Ok(())
    }
}

static NAMED: AtomicU64 = AtomicU64::new(1);

/// One store, as a platform names it: the inbox of the thread its core runs on.
#[derive(Clone, Copy)]
pub struct Host(u64);

/// A store's name, let go of when its thread ends, however it ends.
struct Named(u64);

impl Drop for Named {
    fn drop(&mut self) {
        INBOXES
            .write()
            .unwrap_or_else(PoisonError::into_inner)
            .remove(&self.0);
    }
}

impl Host {
    /// Starts the core's thread, which opens the store at `path` under `key`, the store's key its
    /// platform read from its secret slot (docs/spec/storage/cipher.md, Key), and answers `opened`
    /// with its host before it serves; no caller waits on it. The identity a store opens in
    /// defaults to its selector's key, and that to none.
    pub fn open(
        path: String,
        selector_key: Option<String>,
        identity_key: Option<String>,
        key: [u8; 32],
        performer: Box<dyn Performer>,
        opened: Settled<Self>,
    ) {
        let selector_key = selector_key.unwrap_or_default();
        let identity_key = identity_key.unwrap_or_else(|| selector_key.clone());
        #[expect(
            clippy::unused_result_ok,
            reason = "a thread that cannot start drops its settle unsent, which answers the caller \
                closed"
        )]
        std::thread::Builder::new()
            .name("convex-embedded-host".to_owned())
            .spawn(move || {
                let core = Clock::open().and_then(|(clock, entropy)| {
                    let (poll, waker) = Wait::open()?;
                    Core::open(
                        &path,
                        &selector_key,
                        &identity_key,
                        entropy,
                        key,
                        clock.last,
                    )
                    .map(|core| (core, clock, poll, waker))
                    .map_err(Failure::from)
                });
                match core {
                    Ok((core, clock, wait, waker)) => {
                        let (inbox, events) = mpsc::channel();
                        #[cfg(feature = "endpoint")]
                        let peer = peer::Peer::new(inbox.clone(), Arc::clone(&waker));
                        let named = Named(NAMED.fetch_add(1, Ordering::Relaxed));
                        INBOXES
                            .write()
                            .unwrap_or_else(PoisonError::into_inner)
                            .insert(
                                named.0,
                                Inbox {
                                    events: inbox,
                                    waker,
                                    numbered: AtomicU32::new(1),
                                },
                            );
                        opened.send(Ok(Self(named.0)));
                        let stopped = Runner::new(
                            core,
                            events,
                            wait,
                            clock,
                            performer,
                            #[cfg(feature = "endpoint")]
                            peer,
                        )
                        .serve();
                        drop(named);
                        if let Some((stopped, result)) = stopped {
                            stopped.send(result);
                        }
                    }
                    Err(failure) => opened.send(Err(failure)),
                }
            })
            .ok();
    }

    /// The number a platform names this host by; never zero.
    #[must_use]
    pub const fn handle(self) -> u64 {
        self.0
    }

    /// The host `handle` names, which answers closed once its store has.
    #[must_use]
    pub const fn find(handle: u64) -> Self {
        Self(handle)
    }

    /// Queues `event` for the store's thread. An event refused settles closed once the lock is
    /// let go of, since settling calls the platform, which may open or close a store.
    fn send(self, event: Event) -> Result<(), Failure> {
        let refused = {
            let inboxes = INBOXES.read().unwrap_or_else(PoisonError::into_inner);
            match inboxes.get(&self.0) {
                Some(inbox) => inbox.send(event).err(),
                None => Some(event),
            }
        };
        match refused {
            Some(event) => {
                drop(event);
                Err(closed())
            }
            None => Ok(()),
        }
    }

    /// Answers the call `request` encodes through `answer` on the core's thread.
    pub fn call(self, request: &[u8], answer: Answer) {
        #[cfg(feature = "diagnostics")]
        let answer = {
            tally::call(request.len());
            Answer::new(Box::new(move |reply: binding::Message| {
                tally::reply(reply.len());
                answer.send(reply);
            }))
        };
        match binding::route(request) {
            Some(Mode::Store | Mode::Read | Mode::Core) => {
                #[expect(
                    clippy::unused_result_ok,
                    reason = "a closed store's inbox drops the event, whose settle, dropped \
                        unsent, answers it closed"
                )]
                self.send(Event::Call {
                    request: request.to_vec(),
                    answer,
                })
                .ok();
            }
            None => answer.send(Reply::refused(binding::Refusal::operation())),
        }
    }

    /// Queues `inputs` for the core's next turn: the completions of the effects the platform
    /// performed, the events it observed and its application's calls. A call or watch the inputs
    /// open under the number 0 is numbered by the store, in the order the inbox takes them; the
    /// number the last of them was given is answered, 0 when none was.
    pub fn give(self, mut inputs: Vec<CoreInput<'static>>) -> Result<u32, Failure> {
        let mut given = 0;
        let refused = {
            let inboxes = INBOXES.read().unwrap_or_else(PoisonError::into_inner);
            let Some(inbox) = inboxes.get(&self.0) else {
                return Err(closed());
            };
            for input in &mut inputs {
                if let Some(number) = opened(input).filter(|number| **number == 0) {
                    *number = inbox.numbered.fetch_add(1, Ordering::Relaxed);
                    given = *number;
                }
            }
            inbox.send(Event::Inputs(inputs)).err()
        };
        match refused {
            Some(refused) => {
                drop(refused);
                Err(closed())
            }
            None => Ok(given),
        }
    }

    /// Queues the inputs `bytes` encodes, each a `CoreInput` in turn, as `give` does; inputs that
    /// refuse to decode queue none of them.
    pub fn give_encoded(self, bytes: &[u8]) -> Result<u32, Failure> {
        #[cfg(feature = "diagnostics")]
        tally::give(bytes.len());
        let mut reader = binding::Reader::new(bytes);
        let mut inputs = Vec::new();
        while !reader.rest().is_empty() {
            inputs.push(CoreInput::decode(&mut reader)?.owned());
        }
        self.give(inputs)
    }

    /// Hands the replication client one frame of `socket` and waits until it took it on its
    /// credit: `None` once taken, else the core's reason it reads no more, which the platform
    /// closes the socket with. Only the socket's reader calls it, never the core's thread.
    pub fn frame(self, socket: u32, text: String) -> Result<Option<&'static str>, Failure> {
        #[cfg(feature = "diagnostics")]
        crate::tally::admit();
        let (sent, taken) = mpsc::sync_channel(1);
        self.send(Event::Frame {
            socket,
            text,
            taken: Once::new(
                Box::new(move |taken| {
                    #[expect(
                        clippy::unused_result_ok,
                        reason = "a receiver gone is a caller that stopped waiting for this answer"
                    )]
                    sent.send(taken).ok();
                }),
                || false,
            ),
        })?;
        Ok((!taken.recv().unwrap_or(false)).then_some(Core::UNREAD))
    }

    /// Reads chunk `index` of what the POST `op` sends into `out`, after `storage::CHUNK_ROOM`
    /// bytes of nonce space: whether there was one.
    pub fn chunk(self, op: u32, index: u32, out: &mut Vec<u8>) -> Result<bool, Failure> {
        let (sent, answered) = mpsc::sync_channel(1);
        self.send(Event::Chunk {
            op,
            index,
            out: std::mem::take(out),
            answer: Once::new(
                Box::new(move |answer| {
                    #[expect(
                        clippy::unused_result_ok,
                        reason = "a receiver gone is a caller that stopped waiting for this answer"
                    )]
                    sent.send(answer).ok();
                }),
                || Err(closed()),
            ),
        })?;
        let (read, bytes) = answered.recv().map_err(|_| closed())??;
        *out = bytes;
        Ok(read)
    }

    /// Reads the `size` bytes the transfer `op` reads, a chunk at a time: whether they were all
    /// there.
    pub fn chunks(self, op: u32, size: u64, visit: &mut dyn FnMut(&[u8])) -> Result<bool, Failure> {
        let mut out = Vec::new();
        let mut read = 0;
        let mut index = 0;
        while self.chunk(op, index, &mut out)? {
            let chunk = &out[storage::CHUNK_ROOM..];
            read += chunk.len() as u64;
            visit(chunk);
            index += 1;
        }
        Ok(read == size)
    }

    /// Appends `piece` to the stage the transfer `op` fills.
    pub fn append(self, op: u32, piece: &[u8]) -> Result<(), Failure> {
        let (sent, answer) = mpsc::sync_channel(1);
        self.send(Event::Call {
            request: binding::store_transfer_append(op, piece),
            answer: Answer::new(Box::new(move |reply| {
                #[expect(
                    clippy::unused_result_ok,
                    reason = "a receiver gone is a caller that stopped waiting for this answer"
                )]
                sent.send(reply).ok();
            })),
        })?;
        binding::read_store_transfer_append(
            &answer.recv().unwrap_or_else(|_| Answer::closed()).join(),
        )
    }

    /// Writes the `size` bytes the transfer `op` reads to `path`, through a sibling renamed over it
    /// once whole: whether the store held them all.
    pub fn export(self, op: u32, size: u64, path: &str) -> Result<bool, Failure> {
        let partial = format!("{path}.partial");
        let mut file = std::fs::File::create(&partial).map_err(|error| exported(&error))?;
        let mut written = Ok(());
        let whole = self.chunks(op, size, &mut |chunk| {
            if written.is_ok() {
                written = std::io::Write::write_all(&mut file, chunk);
            }
        });
        drop(file);
        let kept = whole.and_then(|whole| {
            written.map_err(|error| exported(&error))?;
            Ok(whole)
        });
        if !matches!(kept, Ok(true)) {
            #[expect(
                clippy::unused_result_ok,
                reason = "the call returns its own failure; a partial file is never read as whole, \
                    and the next write of the path replaces it"
            )]
            std::fs::remove_file(&partial).ok();
            return kept;
        }
        std::fs::rename(&partial, path).map_err(|error| exported(&error))?;
        Ok(true)
    }

    /// Asks the core's thread to close the store: its last act answers `stopped`, after the store
    /// has released its files and the performer has been dropped.
    pub fn close(self, stopped: Settled<()>) {
        #[expect(
            clippy::unused_result_ok,
            reason = "a closed store's inbox drops the event, whose settle, dropped unsent, \
                answers it closed"
        )]
        self.send(Event::Close(stopped)).ok();
    }

    /// Asks the core's thread to let the store's lease go once the inputs given before this have
    /// run, holding every later event until [`Self::resume`] or a close; `suspended` settles once
    /// the lease is let go (docs/spec/storage/owner.yaml, Suspended).
    pub fn suspend(self, suspended: Settled<()>) {
        #[expect(
            clippy::unused_result_ok,
            reason = "a closed store's inbox drops the event, whose settle, dropped unsent, \
                answers it closed"
        )]
        self.send(Event::Suspend(suspended)).ok();
    }

    /// Asks the core's thread to take the store's lease again, waiting for any other holder, and
    /// serve the events it held; `resumed` settles once the lease is taken.
    pub fn resume(self, resumed: Settled<()>) {
        #[expect(
            clippy::unused_result_ok,
            reason = "a closed store's inbox drops the event, whose settle, dropped unsent, \
                answers it closed"
        )]
        self.send(Event::Resume(resumed)).ok();
    }
}

/// Deletes the store at `path` on a thread of its own, since removing a store's files blocks;
/// `deleted` settles from it.
pub fn delete(path: String, deleted: Settled<()>) {
    #[expect(
        clippy::unused_result_ok,
        reason = "a thread that cannot start drops its settle unsent, which answers the caller \
            closed"
    )]
    std::thread::Builder::new()
        .name("convex-embedded-delete".to_owned())
        .spawn(move || {
            deleted.send(storage::EmbeddedStore::delete(&path).map_err(Failure::from));
        })
        .ok();
}

/// One placing at a time in this process: two stores of one application opening at once would
/// otherwise write the same section's copy over each other.
static PLACING: Mutex<()> = Mutex::new(());

/// Places the application's pack `origin` holds in the directory `dir` on a thread of its own,
/// since copying a section blocks; `placed` settles from it.
pub fn place(origin: Box<dyn pack::Origin + Send>, dir: String, placed: Settled<kernel::Placed>) {
    #[expect(
        clippy::unused_result_ok,
        reason = "a thread that cannot start drops its settle unsent, which answers the caller \
            closed"
    )]
    std::thread::Builder::new()
        .name("convex-embedded-place".to_owned())
        .spawn(move || {
            let held = PLACING.lock().unwrap_or_else(PoisonError::into_inner);
            let result = kernel::place(&*origin, &dir);
            drop(held);
            placed.send(result);
        })
        .ok();
}

/// Reads the application's pack whose manifest is `root` where the build put it, nothing copied
/// (`kernel::mapped`), on a thread of its own, since reading a package's directory blocks;
/// `placed` settles from it.
pub fn map(root: String, placed: Settled<kernel::Placed>) {
    #[expect(
        clippy::unused_result_ok,
        reason = "a thread that cannot start drops its settle unsent, which answers the caller \
            closed"
    )]
    std::thread::Builder::new()
        .name("convex-embedded-map".to_owned())
        .spawn(move || placed.send(kernel::mapped(&root)))
        .ok();
}

/// The number of the call or watch `input` opens, which the store gives when the host leaves
/// it 0; none for an input that opens neither.
fn opened<'a>(input: &'a mut CoreInput<'_>) -> Option<&'a mut u32> {
    match input {
        CoreInput::Start { call, .. }
        | CoreInput::Stop { call }
        | CoreInput::Flush { call }
        | CoreInput::Fence { call, .. }
        | CoreInput::Reset { call }
        | CoreInput::Commit { call, .. }
        | CoreInput::Call { call, .. }
        | CoreInput::Install { call, .. }
        | CoreInput::Arrive { call, .. }
        | CoreInput::Attach { call, .. }
        | CoreInput::Auth { call, .. }
        | CoreInput::Stage { call, .. }
        | CoreInput::Write { call, .. }
        | CoreInput::Open { call, .. }
        | CoreInput::Session { call, .. } => Some(call),
        CoreInput::Watch { watch, .. } => Some(watch),
        _ => None,
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn exported(error: &std::io::Error) -> Failure {
    Failure::coded("EMBEDDED_STORAGE", format!("file export failed: {error}"))
}
