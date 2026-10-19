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
use crate::runner::{closed, Event, Runner};
use crate::{BridgeError, BridgeResult};

/// What a chunk is read from: a stored file's content, or the POST a transfer performs.
#[derive(Clone, Copy)]
pub(crate) enum Source {
    Content(u64),
    Transfer(u32),
}

#[derive(Clone, Copy)]
pub(crate) struct Body {
    pub(crate) content: u64,
    pub(crate) size: u64,
}

pub(crate) struct StoreHost {
    inbox: mpsc::Sender<Event>,
    thread: Mutex<Option<std::thread::JoinHandle<()>>>,
}

impl StoreHost {
    fn open(path: String, selector_key: String, identity_key: String) -> BridgeResult<Self> {
        let (ready, opened) = mpsc::sync_channel(1);
        let (inbox, events) = mpsc::channel();
        let thread = std::thread::Builder::new()
            .name("convex-embedded-mobile-core".to_owned())
            .spawn(move || {
                match Clock::open().and_then(|(clock, entropy)| {
                    Core::open(&path, &selector_key, &identity_key, entropy, clock.last)
                        .map(|core| (core, clock))
                        .map_err(Failure::from)
                }) {
                    Ok((core, clock)) => {
                        if ready.send(Ok(())).is_ok() {
                            Runner::new(core, events, clock).serve();
                        }
                    }
                    Err(error) => {
                        ready.send(Err(error)).ok();
                    }
                }
            })
            .map_err(|error| {
                BridgeError::Host(format!("failed to start the core thread: {error}"))
            })?;
        opened
            .recv()
            .map_err(|_| BridgeError::Closed("the core thread ended during open".to_owned()))?
            .map_err(host_error)?;
        Ok(Self {
            inbox,
            thread: Mutex::new(Some(thread)),
        })
    }

    fn send(&self, event: Event) -> Result<(), Failure> {
        self.inbox.send(event).map_err(|_| closed())
    }

    pub(crate) fn call(&self, request: &[u8]) -> Vec<u8> {
        let (sent, answer) = mpsc::sync_channel(1);
        self.post(
            request,
            Answer::new(Box::new(move |reply| {
                sent.send(reply).ok();
            })),
        );
        answer.recv().unwrap_or_else(|_| Answer::closed())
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

    pub(crate) fn clock_read(&self) -> BridgeResult<f64> {
        binding::read_store_clock_read(&self.call(&binding::store_clock_read())).map_err(host_error)
    }

    /// The answer to one read of the core.
    fn read(&self, read: binding::Read<'_>) -> BridgeResult<binding::ReadAnswer> {
        let answers = binding::read_store_read(&self.call(&binding::store_read(&[read])))
            .map_err(host_error)?;
        match answers.into_iter().next() {
            Some(binding::ReadAnswer::Failed { error }) => Err(host_error(Failure(error))),
            Some(answer) => Ok(answer),
            None => Err(host_error(Failure("the core answered no read".to_owned()))),
        }
    }

    pub(crate) fn body(&self, key: &str) -> BridgeResult<Option<Body>> {
        let binding::ReadAnswer::File { file } = self.read(binding::Read::File {
            storage_id: key.to_owned(),
        })?
        else {
            return Ok(None);
        };
        let Some(metadata) = file else {
            return Ok(None);
        };
        let binding::ReadAnswer::Body { body } = self.read(binding::Read::Body {
            sha256: metadata.sha256,
        })?
        else {
            return Ok(None);
        };
        body.map(|body| {
            Ok(Body {
                content: crate::content_id(body.content)?,
                size: crate::content_id(body.size)?,
            })
        })
        .transpose()
    }

    pub(crate) fn chunk(
        &self,
        source: Source,
        index: u32,
        out: &mut Vec<u8>,
    ) -> BridgeResult<bool> {
        let (sent, answered) = mpsc::sync_channel(1);
        self.send(Event::Chunk {
            source,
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

    pub(crate) fn chunks(&self, body: Body, visit: &mut dyn FnMut(&[u8])) -> BridgeResult<bool> {
        let mut out = Vec::new();
        let mut read = 0;
        let mut index = 0;
        while self.chunk(Source::Content(body.content), index, &mut out)? {
            let chunk = &out[storage::CHUNK_ROOM..];
            read += chunk.len() as u64;
            visit(chunk);
            index += 1;
        }
        Ok(read == body.size)
    }

    pub(crate) fn append(&self, stage: u64, piece: &[u8]) -> BridgeResult<()> {
        let stage = i64::try_from(stage)
            .map_err(|_| BridgeError::Protocol("the file stage is outside i64".to_owned()))?;
        binding::read_store_file_append(&self.call(&binding::store_file_append(stage, piece)))
            .map_err(host_error)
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

    pub(crate) fn export(&self, key: &str, path: &str) -> BridgeResult<bool> {
        let Some(body) = self.body(key)? else {
            return Ok(false);
        };
        let partial = format!("{path}.partial");
        let failed =
            |error: std::io::Error| BridgeError::Host(format!("file export failed: {error}"));
        let mut file = std::fs::File::create(&partial).map_err(failed)?;
        let mut written = Ok(());
        let whole = self.chunks(body, &mut |chunk| {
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

    fn close(&self) -> BridgeResult<()> {
        let Some(thread) = lock(&self.thread).take() else {
            return Ok(());
        };
        let (sent, answered) = mpsc::sync_channel(1);
        self.send(Event::Close(Once::new(
            Box::new(move |result| {
                sent.send(result).ok();
            }),
            || Err(closed()),
        )))
        .ok();
        let result = answered.recv().unwrap_or_else(|_| Err(closed()));
        thread.join().ok();
        result.map_err(host_error)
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

pub(crate) fn open(
    path: String,
    selector_key: Option<String>,
    identity_key: Option<String>,
) -> BridgeResult<u64> {
    let selector_key = selector_key.unwrap_or_default();
    let identity_key = identity_key.unwrap_or_else(|| selector_key.clone());
    let host = Arc::new(StoreHost::open(path, selector_key, identity_key)?);
    let handle = NEXT_HANDLE.fetch_add(1, Ordering::Relaxed);
    if handle == 0 {
        return Err(BridgeError::Protocol(
            "mobile store handle space exhausted".to_owned(),
        ));
    }
    lock(stores()).insert(handle, host);
    Ok(handle)
}

pub(crate) fn read(handle: u64) -> BridgeResult<Arc<StoreHost>> {
    lock(stores())
        .get(&handle)
        .cloned()
        .ok_or_else(|| BridgeError::Closed(format!("unknown or closed store handle {handle}")))
}

pub(crate) fn close(handle: u64) -> BridgeResult<()> {
    let host = read(handle)?;
    let closed = host.close();
    let mut stores = lock(stores());
    if stores
        .get(&handle)
        .is_some_and(|held| Arc::ptr_eq(held, &host))
    {
        stores.remove(&handle);
    }
    closed
}

fn lock<T>(mutex: &Mutex<T>) -> MutexGuard<'_, T> {
    mutex.lock().unwrap_or_else(PoisonError::into_inner)
}
