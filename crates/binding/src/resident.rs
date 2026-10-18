//! The replication driver's effect performer, on the thread its host gives it: it blocks only on
//! its inbox, feeds the driver what arrives there (the host's calls, its socket's frames and
//! closes, the clocks' events, the replies to its own calls), and maps the effects the driver
//! answers with onto the host's calls (`connect`, `send`, `close`, `auth`, `upload`, `download`,
//! `notify`, `backoff`, `synced`), each answered through the inbox, never waited for.

use std::collections::{BTreeMap, VecDeque};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{channel, Receiver, Sender};
use std::sync::{Arc, OnceLock};

use remote::{
    Answered, Command, Effect, Input, RemoteConfig, RemoteDriver, RemoteError, RemoteExit,
    RemoteScope, RemoteStore, SystemClock,
};

use crate::{
    host_auth, host_backoff, host_close, host_connect, host_download, host_notify, host_send,
    host_synced, host_upload, read_auth, read_connect, read_download, read_send, read_upload,
    Failure, HostRequest, RemoteIdentity, Tick, Upload,
};

/// One answer, settled once, from the performer's thread.
type Settle<T> = Box<dyn FnOnce(Result<T, Failure>) + Send>;

/// An answer settled exactly once: by the performer, or with what `dropped` makes when the event
/// carrying it is dropped unanswered (a driver that ended with events still on their way), so no
/// host call waits on an answer that never comes.
struct Once<T: 'static> {
    settle: Option<Box<dyn FnOnce(T) + Send>>,
    dropped: fn() -> T,
}

impl<T> Once<T> {
    fn new(settle: Box<dyn FnOnce(T) + Send>, dropped: fn() -> T) -> Self {
        Self {
            settle: Some(settle),
            dropped,
        }
    }

    fn send(mut self, value: T) {
        if let Some(settle) = self.settle.take() {
            settle(value);
        }
    }
}

impl<T> Drop for Once<T> {
    fn drop(&mut self) {
        if let Some(settle) = self.settle.take() {
            settle((self.dropped)());
        }
    }
}

type Answer = Once<Result<Answered, RemoteError>>;

/// Where a host call's reply goes.
pub type HostReply = Box<dyn FnOnce(Vec<u8>) + Send>;

/// How the performer hands the host its calls: pushed, each with where its reply goes, or queued
/// for a host that asks for them (`remote.next`) and answers each with `remote.answer`.
pub enum Delivery {
    Push(Box<dyn FnMut(Vec<u8>, HostReply) + Send>),
    Poll,
}

enum Event {
    Input(Input),
    Call(Command, Answer),
    Frame {
        socket: u32,
        text: String,
        taken: Once<bool>,
    },
    /// The host answered its call `id`.
    Reply {
        id: u32,
        reply: Vec<u8>,
    },
    /// A polling host asks for its calls.
    Next(Once<Vec<HostRequest>>),
    /// A host waits for the driver's end.
    Ended(Once<Result<(), RemoteExit>>),
}

/// What a host call's reply continues.
#[derive(Clone, Copy)]
enum Hosted {
    Connect(u32),
    Send(u32),
    Token(u32),
    Upload(u32),
    Download(u32),
    Notify,
    Done,
}

/// The host's end of a performer: every operation is an event its thread takes in order.
#[derive(Clone)]
pub struct Resident {
    inbox: Sender<Event>,
    ended: Arc<OnceLock<Result<(), RemoteExit>>>,
}

/// The performer's thread's end: [`Self::serve`] runs it until the driver has ended.
pub struct Performer {
    driver: RemoteDriver,
    inbox: Receiver<Event>,
    /// Where a reply to a pushed host call goes: back into the inbox.
    replies: Sender<Event>,
    delivery: Delivery,
    calls: BTreeMap<u64, Answer>,
    next_call: u64,
    hosted: BTreeMap<u32, Hosted>,
    next_hosted: u32,
    /// Frames waiting for the driver's credit, and the socket that holds it.
    frames: VecDeque<(u32, String, Once<bool>)>,
    credit: Option<u32>,
    /// A polling host's calls not yet handed over, and its ask for them when none waited.
    queued: Vec<HostRequest>,
    asking: Option<Once<Vec<HostRequest>>>,
    watchers: Vec<Once<Result<(), RemoteExit>>>,
    ended: Arc<OnceLock<Result<(), RemoteExit>>>,
}

impl Resident {
    /// The driver over `store`, and the performer its host runs on a thread it gives it.
    #[must_use]
    pub fn open(
        config: RemoteConfig,
        store: impl RemoteStore + Send + 'static,
        delivery: Delivery,
    ) -> (Self, Performer) {
        let (inbox, events) = channel();
        let ended = Arc::new(OnceLock::new());
        let resident = Self {
            inbox: inbox.clone(),
            ended: Arc::clone(&ended),
        };
        let performer = Performer {
            driver: RemoteDriver::open(config, store, SystemClock::default()),
            inbox: events,
            replies: inbox,
            delivery,
            calls: BTreeMap::new(),
            next_call: 0,
            hosted: BTreeMap::new(),
            next_hosted: 0,
            frames: VecDeque::new(),
            credit: None,
            queued: Vec::new(),
            asking: None,
            watchers: Vec::new(),
            ended,
        };
        (resident, performer)
    }

    /// How the driver ended, for a call made after its performer stopped.
    #[cold]
    #[inline(never)]
    fn exit(&self) -> RemoteError {
        match self.ended.get() {
            Some(Err(exit)) => RemoteError::Exited(exit.clone()),
            _ => RemoteError::Closed,
        }
    }

    fn call(
        &self,
        command: Command,
        answer: Box<dyn FnOnce(Result<Answered, RemoteError>) + Send>,
    ) {
        let answer = Once::new(answer, || Err(RemoteError::Closed));
        if let Err(sent) = self.inbox.send(Event::Call(command, answer)) {
            if let Event::Call(_, answer) = sent.0 {
                answer.send(Err(self.exit()));
            }
        }
    }

    pub fn pull(&self, local_progress: bool, settle: Settle<Tick>) {
        self.call(
            Command::Pull { local_progress },
            Box::new(move |answer| {
                settle(match answer {
                    Ok(Answered::Tick(tick)) => Ok(tick.into()),
                    Ok(_) => Err(unexpected()),
                    Err(error) => Err(error.into()),
                });
            }),
        );
    }

    pub fn identity(&self, settle: Settle<RemoteIdentity>) {
        self.call(
            Command::Identity,
            Box::new(move |answer| {
                settle(match answer {
                    Ok(Answered::Identity(accepted)) => Ok(accepted.into()),
                    Ok(_) => Err(unexpected()),
                    Err(error) => Err(error.into()),
                });
            }),
        );
    }

    pub fn scope_write(&self, scope: RemoteScope, settle: Settle<()>) {
        self.call(Command::Scope(scope), done(settle));
    }

    /// Closes the driver, answering once it has ended.
    pub fn close(&self, settle: Settle<()>) {
        self.call(
            Command::Close,
            Box::new(move |answer| {
                settle(match answer {
                    Ok(_) | Err(RemoteError::Closed) => Ok(()),
                    Err(error) => Err(error.into()),
                });
            }),
        );
    }

    /// Offers the driver one frame of `socket`, answering once it took it; `false` means it has
    /// ended and reads nothing more.
    pub fn frame(&self, socket: u32, text: String, taken: Box<dyn FnOnce(bool) + Send>) {
        self.inbox
            .send(Event::Frame {
                socket,
                text,
                taken: Once::new(taken, || false),
            })
            .ok();
    }

    pub fn closed(&self, socket: u32, reason: String) {
        self.inbox
            .send(Event::Input(Input::Closed { socket, reason }))
            .ok();
    }

    /// The host's reconnect clock fired.
    pub fn retry(&self) {
        self.inbox.send(Event::Input(Input::Retry)).ok();
    }

    pub fn network(&self, online: bool) {
        self.inbox.send(Event::Input(Input::Network(online))).ok();
    }

    /// The host answered its call `id`.
    pub fn reply(&self, id: u32, reply: Vec<u8>) {
        self.inbox.send(Event::Reply { id, reply }).ok();
    }

    /// A polling host asks for its calls: answered once one waits, or with none once the driver
    /// ended.
    pub fn next(&self, settle: Settle<Vec<HostRequest>>) {
        let next = Once::new(Box::new(move |requests| settle(Ok(requests))), Vec::new);
        self.inbox.send(Event::Next(next)).ok();
    }

    /// Answers `watch` once the driver ended, with how it ended.
    pub fn ended(&self, watch: Box<dyn FnOnce(Result<(), RemoteExit>) + Send>) {
        let watch = Once::new(watch, || Ok(()));
        if let Err(sent) = self.inbox.send(Event::Ended(watch)) {
            if let Event::Ended(watch) = sent.0 {
                watch.send(self.ended.get().cloned().unwrap_or(Ok(())));
            }
        }
    }
}

fn done(settle: Settle<()>) -> Box<dyn FnOnce(Result<Answered, RemoteError>) + Send> {
    Box::new(move |answer| settle(answer.map(|_| ()).map_err(Failure::from)))
}

#[cold]
#[inline(never)]
fn unexpected() -> Failure {
    Failure("[convex-embedded:EMBEDDED_INVARIANT] the driver answered another call".to_owned())
}

impl Performer {
    /// Serves the driver until it has ended: what is queued then is answered as the end answers
    /// it, and what arrives after settles as its event drops.
    pub fn serve(mut self) {
        while let Ok(event) = self.inbox.recv() {
            self.event(event);
            if self.ended.get().is_some() {
                break;
            }
        }
        while let Ok(event) = self.inbox.try_recv() {
            self.event(event);
        }
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Input(input) => self.input(input),
            Event::Call(command, answer) => {
                self.next_call += 1;
                let call = self.next_call;
                self.calls.insert(call, answer);
                self.input(Input::Call { call, command });
            }
            Event::Frame {
                socket,
                text,
                taken,
            } => {
                if self.ended.get().is_some() {
                    taken.send(false);
                    return;
                }
                self.frames.push_back((socket, text, taken));
            }
            Event::Reply { id, reply } => {
                let Some(hosted) = self.hosted.remove(&id) else {
                    return;
                };
                if let Some(input) = Self::replied(hosted, &reply) {
                    self.input(input);
                }
            }
            Event::Next(next) => {
                if self.queued.is_empty() && self.ended.get().is_none() {
                    self.asking = Some(next);
                } else {
                    next.send(std::mem::take(&mut self.queued));
                }
            }
            Event::Ended(watch) => match self.ended.get() {
                Some(ended) => watch.send(ended.clone()),
                None => self.watchers.push(watch),
            },
        }
        self.feed();
    }

    /// The input a host call's reply makes, if any: a send the host failed closes its socket.
    fn replied(hosted: Hosted, reply: &[u8]) -> Option<Input> {
        let failed = |Failure(message)| message;
        Some(match hosted {
            Hosted::Connect(socket) => Input::Connected {
                socket,
                result: read_connect(reply).map_err(failed),
            },
            Hosted::Send(socket) => match read_send(reply) {
                Ok(()) => return None,
                Err(Failure(reason)) => Input::Closed { socket, reason },
            },
            Hosted::Token(op) => Input::Token {
                op,
                result: read_auth(reply).map_err(failed),
            },
            Hosted::Upload(op) => Input::Uploaded {
                op,
                result: read_upload(reply)
                    .map(|reply| remote::upload::RemoteUploadReply {
                        status: reply.status,
                        body: reply.body,
                    })
                    .map_err(failed),
            },
            Hosted::Download(op) => Input::Downloaded {
                op,
                result: read_download(reply).map_err(failed),
            },
            Hosted::Notify => Input::Notified,
            Hosted::Done => return None,
        })
    }

    /// Hands the driver the frames its credit admits.
    fn feed(&mut self) {
        while let Some(credit) = self.credit {
            let Some((socket, text, taken)) = self.frames.pop_front() else {
                return;
            };
            if socket == credit {
                self.credit = None;
            }
            self.input(Input::Frame { socket, text });
            taken.send(self.ended.get().is_none());
        }
    }

    /// Feeds one input to the driver and performs what it answers. A driver that panics ends: its
    /// calls answer the panic, and nothing it held is used again.
    fn input(&mut self, input: Input) {
        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| self.driver.input(input))) {
            self.driver
                .panicked(RemoteExit::panic(payload.as_ref(), None));
        }
        let effects = self.driver.effects();
        for effect in effects {
            self.perform(effect);
        }
    }

    fn perform(&mut self, effect: Effect) {
        match effect {
            Effect::Connect {
                socket,
                url,
                header,
            } => self.host(host_connect(socket, &url, &header), Hosted::Connect(socket)),
            Effect::Send { socket, frame } => {
                self.host(host_send(socket, &frame), Hosted::Send(socket));
            }
            Effect::Receive { socket } => self.credit = Some(socket),
            Effect::Close { socket } => self.host(host_close(socket), Hosted::Done),
            Effect::Auth { op, force_refresh } => {
                self.host(host_auth(force_refresh), Hosted::Token(op));
            }
            Effect::Upload { op, request } => {
                let upload = Upload {
                    content: i64::try_from(request.content).unwrap_or(i64::MAX),
                    size: request.size,
                    content_type: request.content_type,
                    upload_url: request.upload_url,
                };
                self.host(host_upload(&upload), Hosted::Upload(op));
            }
            Effect::Download {
                op,
                url,
                stage,
                chunk,
            } => {
                let stage = i64::try_from(stage).unwrap_or(i64::MAX);
                self.host(host_download(&url, stage, chunk), Hosted::Download(op));
            }
            Effect::Backoff => self.host(host_backoff(), Hosted::Done),
            Effect::Synced => self.host(host_synced(), Hosted::Done),
            Effect::Notify(tick) => self.host(host_notify(&tick.into()), Hosted::Notify),
            Effect::Answer { call, answer } => {
                if let Some(settle) = self.calls.remove(&call) {
                    settle.send(answer);
                }
            }
            Effect::Ended(ended) => {
                self.ended.set(ended.clone()).ok();
                for (_, _, taken) in self.frames.drain(..) {
                    taken.send(false);
                }
                if let Some(asking) = self.asking.take() {
                    asking.send(std::mem::take(&mut self.queued));
                }
                for watch in self.watchers.drain(..) {
                    watch.send(ended.clone());
                }
            }
        }
    }

    /// Hands the host one call, its reply continuing `hosted`.
    fn host(&mut self, request: Vec<u8>, hosted: Hosted) {
        self.next_hosted = self.next_hosted.wrapping_add(1);
        let id = self.next_hosted;
        self.hosted.insert(id, hosted);
        match &mut self.delivery {
            Delivery::Push(push) => {
                let replies = self.replies.clone();
                push(
                    request,
                    Box::new(move |reply| {
                        replies.send(Event::Reply { id, reply }).ok();
                    }),
                );
            }
            Delivery::Poll => {
                self.queued.push(HostRequest { id, call: request });
                if let Some(asking) = self.asking.take() {
                    asking.send(std::mem::take(&mut self.queued));
                }
            }
        }
    }
}
