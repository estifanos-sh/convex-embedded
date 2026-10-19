use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc, Arc, Mutex, MutexGuard, OnceLock, PoisonError,
};

use binding::{Failure, Mode, Reply, Settle};
use device::Core;

pub(crate) use crate::answer::Answer;
use crate::clock::Clock;
use crate::once::Once;
use crate::runner::{closed, Event, Runner, Settled};
use crate::{BridgeError, BridgeResult};

pub(crate) struct StoreHost {
    inbox: mpsc::Sender<Event>,
}

impl StoreHost {
    /// Starts the serial core thread, which opens the core itself, registers the host under a new
    /// handle and settles `opened` with it before it serves; no caller waits on it.
    fn open_with(path: String, selector_key: String, identity_key: String, opened: Settled<u64>) {
        let (inbox, events) = mpsc::channel();
        let host = Self { inbox };
        std::thread::Builder::new()
            .name("convex-embedded-mobile-core".to_owned())
            .spawn(move || {
                match Clock::open().and_then(|(clock, entropy)| {
                    Core::open(&path, &selector_key, &identity_key, entropy, clock.last)
                        .map(|core| (core, clock))
                        .map_err(Failure::from)
                }) {
                    Ok((core, clock)) => match register(host) {
                        Ok(handle) => {
                            opened.send(Ok(handle));
                            Runner::new(core, events, clock).serve();
                        }
                        Err(error) => opened.send(Err(Failure(error.marker()))),
                    },
                    Err(error) => opened.send(Err(error)),
                }
            })
            .ok();
    }

    fn send(&self, event: Event) -> Result<(), Failure> {
        self.inbox.send(event).map_err(|_| closed())
    }

    /// Hands `request` to the core's own `call` on its thread, which answers the calls a
    /// transfer makes by its operation as it answers the store's.
    fn run(&self, request: Vec<u8>, answer: Answer) {
        self.send(Event::Call { request, answer }).ok();
    }

    pub(crate) fn post(&self, request: &[u8], answer: Answer) {
        match binding::route(request) {
            Some(Mode::Core) => match binding::CoreCall::decode(request) {
                Ok(call) => call.answer(self, Box::new(move |reply| answer.send(reply.join()))),
                Err(refusal) => answer.send(Reply::refused(refusal)),
            },
            Some(_) => {
                self.send(Event::Call {
                    request: request.to_vec(),
                    answer,
                })
                .ok();
            }
            None => answer.send(Reply::refused(binding::Refusal::operation())),
        }
    }

    pub(crate) fn chunk(&self, op: u32, index: u32, out: &mut Vec<u8>) -> BridgeResult<bool> {
        let (sent, answered) = mpsc::sync_channel(1);
        self.send(Event::Chunk {
            op,
            index,
            out: std::mem::take(out),
            answer: Once::new(
                Box::new(move |answer| {
                    sent.send(answer).ok();
                }),
                || Err(closed()),
            ),
        })
        .map_err(host_error)?;
        let (read, bytes) = answered
            .recv()
            .map_err(|_| host_error(closed()))?
            .map_err(host_error)?;
        *out = bytes;
        Ok(read)
    }

    /// Reads the `size` bytes the transfer `op` reads, a chunk at a time, whether they were all
    /// there.
    pub(crate) fn chunks(
        &self,
        op: u32,
        size: u64,
        visit: &mut dyn FnMut(&[u8]),
    ) -> BridgeResult<bool> {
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

    pub(crate) fn transfer(&self, op: u32, piece: &[u8]) -> BridgeResult<()> {
        let (sent, answer) = mpsc::sync_channel(1);
        self.run(
            binding::store_transfer_append(op, piece),
            Answer::new(Box::new(move |reply| {
                sent.send(reply).ok();
            })),
        );
        binding::read_store_transfer_append(&answer.recv().unwrap_or_else(|_| Answer::closed()))
            .map_err(host_error)
    }

    pub(crate) fn export(&self, op: u32, size: u64, path: &str) -> BridgeResult<bool> {
        let partial = format!("{path}.partial");
        let failed =
            |error: std::io::Error| BridgeError::Host(format!("file export failed: {error}"));
        let mut file = std::fs::File::create(&partial).map_err(failed)?;
        let mut written = Ok(());
        let whole = self.chunks(op, size, &mut |chunk| {
            if written.is_ok() {
                written = std::io::Write::write_all(&mut file, chunk);
            }
        });
        drop(file);
        let kept = whole.and_then(|whole| {
            written.map_err(failed)?;
            Ok(whole)
        });
        if !matches!(kept, Ok(true)) {
            std::fs::remove_file(&partial).ok();
            return kept;
        }
        std::fs::rename(&partial, path).map_err(failed)?;
        Ok(true)
    }

    pub(crate) fn frame(&self, socket: u32, text: String) -> BridgeResult<bool> {
        let (sent, answer) = mpsc::sync_channel(1);
        self.send(Event::Frame {
            socket,
            text,
            taken: Once::new(
                Box::new(move |taken| {
                    sent.send(taken).ok();
                }),
                || false,
            ),
        })
        .map_err(host_error)?;
        Ok(answer.recv().unwrap_or(false))
    }
}

impl binding::CorePort for StoreHost {
    fn core_give(&self, inputs: Vec<u8>, settle: Settle<()>) {
        self.send(Event::Give {
            inputs,
            answer: Once::new(settle, || Err(closed())),
        })
        .ok();
    }

    fn core_next(&self, settle: Settle<Option<Vec<u8>>>) {
        self.send(Event::Next(Once::new(settle, || Err(closed()))))
            .ok();
    }

    fn transfer_chunk(&self, op: u32, index: u32, settle: Settle<Option<Vec<u8>>>) {
        self.run(
            binding::store_transfer_chunk(op, index),
            Answer::new(Box::new(move |reply| {
                settle(binding::read_store_transfer_chunk(&reply));
            })),
        );
    }

    fn transfer_append(&self, op: u32, piece: Vec<u8>, settle: Settle<()>) {
        self.run(
            binding::store_transfer_append(op, &piece),
            Answer::new(Box::new(move |reply| {
                settle(binding::read_store_transfer_append(&reply));
            })),
        );
    }
}

#[cold]
#[inline(never)]
fn host_error(Failure(message): Failure) -> BridgeError {
    BridgeError::Encoded(message)
}

static NEXT_HANDLE: AtomicU64 = AtomicU64::new(1);
static STORES: OnceLock<Mutex<HashMap<u64, Arc<StoreHost>>>> = OnceLock::new();

fn stores() -> &'static Mutex<HashMap<u64, Arc<StoreHost>>> {
    STORES.get_or_init(|| Mutex::new(HashMap::new()))
}

fn register(host: StoreHost) -> BridgeResult<u64> {
    let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
    if handle == 0 {
        return Err(BridgeError::Protocol(
            "mobile store handle space exhausted".to_owned(),
        ));
    }
    lock(stores()).insert(handle, Arc::new(host));
    Ok(handle)
}

pub(crate) fn open_with(
    path: String,
    selector_key: Option<String>,
    identity_key: Option<String>,
    opened: Settled<u64>,
) {
    let selector_key = selector_key.unwrap_or_default();
    let identity_key = identity_key.unwrap_or_else(|| selector_key.clone());
    StoreHost::open_with(path, selector_key, identity_key, opened);
}

#[cfg(any(target_os = "android", feature = "abi"))]
pub(crate) fn open(
    path: String,
    selector_key: Option<String>,
    identity_key: Option<String>,
) -> BridgeResult<u64> {
    let (sent, answered) = mpsc::sync_channel(1);
    open_with(path, selector_key, identity_key, wait(sent));
    answered
        .recv()
        .unwrap_or_else(|_| Err(closed()))
        .map_err(host_error)
}

pub(crate) fn read(handle: u64) -> BridgeResult<Arc<StoreHost>> {
    lock(stores())
        .get(&handle)
        .cloned()
        .ok_or_else(|| BridgeError::Closed(format!("unknown or closed store handle {handle}")))
}

/// Asks the core thread to stop; its last act removes the handle and settles `stopped`, after
/// the store has released its files.
pub(crate) fn close_with(handle: u64, stopped: Settled<()>) {
    match read(handle) {
        Ok(host) => {
            let event = Event::Close(Once::new(
                Box::new(move |result| {
                    lock(stores()).remove(&handle);
                    stopped.send(result);
                }),
                || Err(closed()),
            ));
            host.send(event).ok();
        }
        Err(error) => stopped.send(Err(Failure(error.marker()))),
    }
}

#[cfg(any(target_os = "android", feature = "abi"))]
pub(crate) fn close(handle: u64) -> BridgeResult<()> {
    let (sent, answered) = mpsc::sync_channel(1);
    close_with(handle, wait(sent));
    answered
        .recv()
        .unwrap_or_else(|_| Err(closed()))
        .map_err(host_error)
}

/// A settle that hands its result to the thread blocked on the paired receiver, for the
/// synchronous callers (the JNI host).
#[cfg(any(target_os = "android", feature = "abi"))]
fn wait<T: Send + 'static>(sent: mpsc::SyncSender<Result<T, Failure>>) -> Settled<T> {
    Once::new(
        Box::new(move |result| {
            sent.send(result).ok();
        }),
        || Err(closed()),
    )
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
