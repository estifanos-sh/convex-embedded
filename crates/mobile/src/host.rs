use std::collections::HashMap;
use std::sync::{
    atomic::{AtomicU64, Ordering},
    mpsc, Arc, Mutex, MutexGuard, OnceLock, PoisonError,
};

use binding::{CoreAnswer, CoreInput, Failure, Mode, RemoteOptions, Reply, Settle, Tick};
use device::Core;

pub(crate) use crate::answer::Answer;
use crate::clock::Clock;
use crate::once::Once;
use crate::runner::{closed, unexpected, Event, Runner};
use crate::{BridgeError, BridgeResult};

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

    fn input(&self, input: CoreInput, answer: Settle<CoreAnswer>) {
        self.send(Event::Input {
            input,
            answer: Some(Once::new(answer, || Err(closed()))),
        })
        .ok();
    }

    fn give(&self, input: CoreInput, settle: Settle<()>) {
        settle(self.send(Event::Input {
            input,
            answer: None,
        }));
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

    pub(crate) fn post(&self, request: &[u8], answer: Answer) {
        match binding::route(request) {
            Some(Mode::Remote) => match binding::RemoteCall::decode(request) {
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

    pub(crate) fn body(&self, key: &str) -> BridgeResult<Option<Body>> {
        let Some(metadata) =
            binding::read_store_file_read(&self.call(&binding::store_file_read(key)))
                .map_err(host_error)?
        else {
            return Ok(None);
        };
        let body =
            binding::read_store_file_body(&self.call(&binding::store_file_body(&metadata.sha256)))
                .map_err(host_error)?;
        body.map(|body| {
            Ok(Body {
                content: crate::content_id(body.content)?,
                size: crate::content_id(body.size)?,
            })
        })
        .transpose()
    }

    pub(crate) fn chunk(&self, content: u64, index: u32, out: &mut Vec<u8>) -> BridgeResult<bool> {
        let (sent, answered) = mpsc::sync_channel(1);
        self.send(Event::Chunk {
            content,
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
        while self.chunk(body.content, index, &mut out)? {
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
        let (stopped, stop) = mpsc::sync_channel(1);
        binding::Remote::remote_close(
            self,
            Box::new(move |result| {
                stopped.send(result).ok();
            }),
        );
        let remote = stop.recv().unwrap_or_else(|_| Err(closed()));
        let (sent, answer) = mpsc::sync_channel(1);
        self.send(Event::Close(Once::new(
            Box::new(move |result| {
                sent.send(result).ok();
            }),
            || Err(closed()),
        )))
        .ok();
        let closed = answer.recv().unwrap_or_else(|_| Err(closed()));
        thread.join().ok();
        closed.and(remote).map_err(host_error)
    }
}

impl binding::Remote for StoreHost {
    fn remote_start(&self, options: RemoteOptions, settle: Settle<()>) {
        self.input(CoreInput::Start { call: 0, options }, done(settle));
    }

    fn remote_close(&self, settle: Settle<()>) {
        self.input(CoreInput::Stop { call: 0 }, done(settle));
    }

    fn remote_pull(&self, local_progress: bool, settle: Settle<Tick>) {
        self.input(
            CoreInput::Pull {
                call: 0,
                local_progress,
            },
            Box::new(move |answer| {
                settle(match answer {
                    Ok(CoreAnswer::Tick { tick }) => Ok(tick),
                    Ok(_) => Err(unexpected()),
                    Err(failure) => Err(failure),
                });
            }),
        );
    }

    fn remote_identity(&self, settle: Settle<binding::RemoteIdentity>) {
        self.input(
            CoreInput::Identity { call: 0 },
            Box::new(move |answer| {
                settle(match answer {
                    Ok(CoreAnswer::Identity { identity }) => Ok(identity),
                    Ok(_) => Err(unexpected()),
                    Err(failure) => Err(failure),
                });
            }),
        );
    }

    fn remote_scope_write(&self, scope: binding::Scope, settle: Settle<()>) {
        self.input(CoreInput::Scope { call: 0, scope }, done(settle));
    }

    fn remote_next(&self, settle: Settle<Vec<binding::HostRequest>>) {
        self.send(Event::Next(Once::new(settle, || Err(closed()))))
            .ok();
    }

    fn remote_answer(&self, id: u32, bytes: Vec<u8>, settle: Settle<()>) {
        settle(self.send(Event::Reply { id, bytes }));
    }

    fn remote_frame(&self, socket: u32, text: String, settle: Settle<bool>) {
        self.send(Event::Frame {
            socket,
            text,
            taken: Once::new(Box::new(move |taken| settle(Ok(taken))), || false),
        })
        .ok();
    }

    fn remote_closed(&self, socket: u32, reason: String, settle: Settle<()>) {
        self.give(CoreInput::Closed { socket, reason }, settle);
    }

    fn remote_retry(&self, settle: Settle<()>) {
        self.give(CoreInput::Retry, settle);
    }

    fn remote_network(&self, online: bool, settle: Settle<()>) {
        self.give(CoreInput::Network { online }, settle);
    }
}

fn done(settle: Settle<()>) -> Settle<CoreAnswer> {
    Box::new(move |answer| {
        settle(match answer {
            Ok(CoreAnswer::Done) => Ok(()),
            Ok(_) => Err(unexpected()),
            Err(failure) => Err(failure),
        });
    })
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
        return Err(BridgeError::Host(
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
