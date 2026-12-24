//! docs/spec/runtime/host.yaml, Loop, Named, Shim, Failed

#[cfg(feature = "abi-c")]
pub mod abi;

/// docs/spec/storage/arenas.md, Regions; docs/spec/runtime/host.yaml, Shim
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
mod sync;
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
#[cfg(feature = "counters")]
pub use peer::Peered;
pub use performer::{Performer, Turn};
pub use sync::SyncThread;

use crate::clock::Clock;
use crate::runner::{Event, Runner, Wait, closed};

/// docs/spec/runtime/host.yaml, Settled
pub type Settled<T> = Once<Result<T, Failure>>;

/// docs/spec/runtime/host.yaml, Named
static INBOXES: RwLock<BTreeMap<u64, Inbox>> = RwLock::new(BTreeMap::new());

/// docs/spec/runtime/host.yaml, Named
struct Inbox {
    events: Sender<Event>,
    waker: Arc<mio::Waker>,
    numbered: AtomicU32,
}

impl Inbox {
    /// docs/spec/runtime/host.yaml, Named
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

/// docs/spec/runtime/host.yaml, Named
#[derive(Clone, Copy)]
pub struct Host(u64);

/// docs/spec/runtime/host.yaml, Named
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
    /// docs/spec/runtime/host.yaml, Opened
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
            .name("embedded-host".to_owned())
            .spawn(move || {
                let (inbox, events) = mpsc::channel();
                let core = Clock::open().and_then(|(clock, entropy)| {
                    let (poll, waker) = Wait::open()?;
                    let woken = Arc::clone(&waker);
                    let told = inbox.clone();
                    let syncer = SyncThread::open(move || {
                        if told.send(Event::Synced).is_ok() {
                            #[expect(
                                clippy::unused_result_ok,
                                reason = "docs/spec/runtime/host.yaml, Synced"
                            )]
                            woken.wake().ok();
                        }
                    })?;
                    Core::open(
                        &path,
                        &selector_key,
                        &identity_key,
                        entropy,
                        key,
                        clock.last,
                        Arc::new(syncer),
                    )
                    .map(|core| (core, clock, poll, waker))
                    .map_err(Failure::from)
                });
                match core {
                    Ok((core, clock, wait, waker)) => {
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

    /// docs/spec/runtime/host.yaml, Named
    #[must_use]
    pub const fn handle(self) -> u64 {
        self.0
    }

    /// docs/spec/runtime/host.yaml, Named
    #[must_use]
    pub const fn find(handle: u64) -> Self {
        Self(handle)
    }

    /// docs/spec/runtime/host.yaml, Named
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

    /// docs/spec/runtime/host.yaml, Numbered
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

    /// docs/spec/runtime/host.yaml, Numbered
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

    /// docs/spec/runtime/host.yaml, Numbered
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

    /// docs/spec/runtime/host.yaml, Framed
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
        Ok((!taken.recv().unwrap_or(false)).then_some(Core::unread()))
    }

    /// docs/spec/runtime/host.yaml, Chunked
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

    /// docs/spec/runtime/host.yaml, Chunked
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

    /// docs/spec/runtime/host.yaml, Chunked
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

    /// docs/spec/runtime/host.yaml, Chunked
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

    /// docs/spec/runtime/host.yaml, Closed
    pub fn close(self, stopped: Settled<()>) {
        #[expect(
            clippy::unused_result_ok,
            reason = "a closed store's inbox drops the event, whose settle, dropped unsent, \
                answers it closed"
        )]
        self.send(Event::Close(stopped)).ok();
    }

    /// docs/spec/runtime/host.yaml, Leased
    pub fn suspend(self, suspended: Settled<()>) {
        #[expect(
            clippy::unused_result_ok,
            reason = "a closed store's inbox drops the event, whose settle, dropped unsent, \
                answers it closed"
        )]
        self.send(Event::Suspend(suspended)).ok();
    }

    /// docs/spec/runtime/host.yaml, Leased
    pub fn resume(self, resumed: Settled<()>) {
        #[expect(
            clippy::unused_result_ok,
            reason = "a closed store's inbox drops the event, whose settle, dropped unsent, \
                answers it closed"
        )]
        self.send(Event::Resume(resumed)).ok();
    }
}

#[cfg(feature = "counters")]
impl Host {
    /// docs/spec/storage/end.md, Unwind
    pub fn panic_next(self) -> Result<(), Failure> {
        self.send(runner::Event::Bench(runner::Bench::PanicNext))
    }

    /// docs/spec/storage/end.md, Corrupt
    pub fn corrupt(self) -> Result<(), Failure> {
        self.send(runner::Event::Bench(runner::Bench::Corrupt))
    }

    /// docs/spec/runtime/kernel.yaml, Supervised
    pub fn stall(self, answer: Settled<Option<String>>) {
        #[expect(
            clippy::unused_result_ok,
            reason = "a closed store's inbox drops the event, whose settle, dropped unsent, \
                answers it closed"
        )]
        self.send(runner::Event::Bench(runner::Bench::Stall(answer)))
            .ok();
    }

    /// docs/spec/runtime/host.yaml, Peered
    pub fn peered(self, answer: Settled<peer::Peered>) {
        #[expect(
            clippy::unused_result_ok,
            reason = "a closed store's inbox drops the event, whose settle, dropped unsent, \
                answers it closed"
        )]
        self.send(runner::Event::Bench(runner::Bench::Peered(answer)))
            .ok();
    }
}

/// docs/spec/runtime/host.yaml, Apart
pub fn delete(path: String, deleted: Settled<()>) {
    #[expect(
        clippy::unused_result_ok,
        reason = "a thread that cannot start drops its settle unsent, which answers the caller \
            closed"
    )]
    std::thread::Builder::new()
        .name("embedded-delete".to_owned())
        .spawn(move || {
            deleted.send(storage::EmbeddedStore::delete(&path).map_err(Failure::from));
        })
        .ok();
}

/// docs/spec/runtime/host.yaml, Apart, Placed
static PLACING: Mutex<()> = Mutex::new(());

/// docs/spec/runtime/host.yaml, Apart, Placed
pub fn place(origin: Box<dyn pack::Origin + Send>, dir: String, placed: Settled<kernel::Placed>) {
    #[expect(
        clippy::unused_result_ok,
        reason = "a thread that cannot start drops its settle unsent, which answers the caller \
            closed"
    )]
    std::thread::Builder::new()
        .name("embedded-place".to_owned())
        .spawn(move || {
            let held = PLACING.lock().unwrap_or_else(PoisonError::into_inner);
            let result = kernel::place(&*origin, &dir);
            drop(held);
            placed.send(result);
        })
        .ok();
}

/// docs/spec/runtime/host.yaml, Placed
pub fn map(root: String, placed: Settled<kernel::Placed>) {
    #[expect(
        clippy::unused_result_ok,
        reason = "a thread that cannot start drops its settle unsent, which answers the caller \
            closed"
    )]
    std::thread::Builder::new()
        .name("embedded-map".to_owned())
        .spawn(move || placed.send(kernel::mapped(&root)))
        .ok();
}

/// docs/spec/runtime/host.yaml, Numbered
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
        | CoreInput::Open { call, .. } => Some(call),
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
