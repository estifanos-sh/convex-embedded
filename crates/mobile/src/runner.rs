use std::collections::{BTreeMap, VecDeque};
use std::sync::mpsc::{Receiver, TryRecvError};

use binding::{CoreAnswer, CoreEffect, CoreInput, Failure, HostRequest, Reply, Writer};
use device::Core;

use crate::answer::Answer;
use crate::clock::Clock;
use crate::once::Once;

pub(crate) type Settled<T> = Once<Result<T, Failure>>;

struct Pending {
    answer: Settled<CoreAnswer>,
    start: bool,
}

pub(crate) enum Event {
    Call {
        request: Vec<u8>,
        answer: Answer,
    },
    Input {
        input: CoreInput,
        answer: Option<Settled<CoreAnswer>>,
    },
    Frame {
        socket: u32,
        text: String,
        taken: Once<bool>,
    },
    Next(Settled<Vec<HostRequest>>),
    Reply {
        id: u32,
        bytes: Vec<u8>,
    },
    Chunk {
        content: u64,
        index: u32,
        out: Vec<u8>,
        answer: Once<Result<(bool, Vec<u8>), Failure>>,
    },
    Close(Settled<()>),
}

enum State {
    Open,
    Failed(Failure),
}

enum RemoteState {
    Open,
    Closed,
}

#[derive(Clone, Copy)]
enum Hosted {
    Connect(u32),
    Send(u32),
    Token(u32),
    Upload(u32),
    Download(u32),
    Notify(u32),
    Done,
}

pub(crate) struct Runner {
    core: Core,
    clock: Clock,
    events: Receiver<Event>,
    state: State,
    remote: RemoteState,
    inputs: Writer,
    calls: BTreeMap<u32, Pending>,
    next_call: u32,
    hosted: BTreeMap<u32, Hosted>,
    next_hosted: u32,
    queued: Vec<HostRequest>,
    asking: Option<Settled<Vec<HostRequest>>>,
    frames: VecDeque<Once<bool>>,
}

impl Runner {
    pub(crate) fn new(core: Core, events: Receiver<Event>, clock: Clock) -> Self {
        Self {
            core,
            clock,
            events,
            state: State::Open,
            remote: RemoteState::Closed,
            inputs: Writer::default(),
            calls: BTreeMap::new(),
            next_call: 0,
            hosted: BTreeMap::new(),
            next_hosted: 0,
            queued: Vec::new(),
            asking: None,
            frames: VecDeque::new(),
        }
    }

    pub(crate) fn serve(mut self) {
        let mut busy = false;
        loop {
            let event = match self.events.try_recv() {
                Ok(event) => Some(event),
                Err(TryRecvError::Disconnected) => break,
                Err(TryRecvError::Empty) if busy => None,
                Err(TryRecvError::Empty) => match self.events.recv() {
                    Ok(event) => Some(event),
                    Err(_) => break,
                },
            };
            if let Err(failure) = self.clock.read() {
                self.fail(failure);
            }
            if let Some(event) = event {
                if !self.event(event) {
                    return;
                }
            }
            busy = self.turn();
        }
        self.core.close(self.clock.last).ok();
    }

    fn event(&mut self, event: Event) -> bool {
        match event {
            Event::Call { request, answer } => answer.send(match &self.state {
                State::Open => self.core.call(self.clock.last, &request).join(),
                State::Failed(failure) => Reply::failed(failure.clone()),
            }),
            Event::Input { mut input, answer } => {
                if let State::Failed(failure) = &self.state {
                    if let Some(answer) = answer {
                        answer.send(Err(failure.clone()));
                    }
                    return true;
                }
                if let Some(answer) = answer {
                    let Some(call) = self.next_call.checked_add(1) else {
                        answer.send(Err(exhausted()));
                        return true;
                    };
                    self.next_call = call;
                    match &mut input {
                        CoreInput::Start { call: id, .. }
                        | CoreInput::Stop { call: id }
                        | CoreInput::Pull { call: id, .. }
                        | CoreInput::Identity { call: id }
                        | CoreInput::Scope { call: id, .. } => *id = call,
                        _ => {
                            answer.send(Err(unexpected()));
                            return true;
                        }
                    }
                    self.calls.insert(
                        call,
                        Pending {
                            answer,
                            start: matches!(input, CoreInput::Start { .. }),
                        },
                    );
                }
                input.encode(&mut self.inputs);
            }
            Event::Frame {
                socket,
                text,
                taken,
            } => {
                if matches!(self.state, State::Failed(_))
                    || matches!(self.remote, RemoteState::Closed)
                {
                    taken.send(false);
                } else {
                    self.frames.push_back(taken);
                    CoreInput::Frame { socket, text }.encode(&mut self.inputs);
                }
            }
            Event::Next(next) => match &self.state {
                State::Failed(failure) => next.send(Err(failure.clone())),
                State::Open
                    if self.queued.is_empty() && matches!(self.remote, RemoteState::Open) =>
                {
                    self.asking = Some(next);
                }
                State::Open => next.send(Ok(std::mem::take(&mut self.queued))),
            },
            Event::Reply { id, bytes } => {
                if let Some(hosted) = self.hosted.remove(&id) {
                    if let Some(input) = Self::replied(hosted, &bytes) {
                        input.encode(&mut self.inputs);
                    }
                }
            }
            Event::Chunk {
                content,
                index,
                mut out,
                answer,
            } => {
                let read = match &self.state {
                    State::Open => self
                        .core
                        .chunk(self.clock.last, content, index, &mut out)
                        .map_err(Failure::from),
                    State::Failed(failure) => Err(failure.clone()),
                };
                answer.send(read.map(|read| (read, out)));
            }
            Event::Close(answer) => {
                answer.send(self.core.close(self.clock.last).map_err(Failure::from));
                return false;
            }
        }
        true
    }

    fn turn(&mut self) -> bool {
        if matches!(self.state, State::Failed(_)) {
            return false;
        }
        let inputs = std::mem::take(&mut self.inputs).finish();
        let reply = self.core.exchange(self.clock.last, &inputs);
        let mut effects = Vec::new();
        let answered = Reply::decode(&reply, &mut |input| {
            let busy = input.bool()?;
            while !input.rest().is_empty() {
                effects.push(CoreEffect::decode(input)?);
            }
            Ok(busy)
        });
        match answered {
            Ok(busy) => {
                for effect in effects {
                    self.perform(effect);
                }
                busy
            }
            Err(failure) => {
                self.fail(failure);
                false
            }
        }
    }

    fn replied(hosted: Hosted, bytes: &[u8]) -> Option<CoreInput> {
        Some(match hosted {
            Hosted::Connect(socket) => CoreInput::Connected {
                socket,
                failure: binding::read_connect(bytes).err().map(|failure| failure.0),
            },
            Hosted::Send(socket) => match binding::read_send(bytes) {
                Ok(()) => return None,
                Err(Failure(reason)) => CoreInput::Closed { socket, reason },
            },
            Hosted::Token(op) => match binding::read_auth(bytes) {
                Ok(token) => CoreInput::Token {
                    op,
                    token,
                    failure: None,
                },
                Err(Failure(failure)) => CoreInput::Token {
                    op,
                    token: None,
                    failure: Some(failure),
                },
            },
            Hosted::Upload(op) => match binding::read_upload(bytes) {
                Ok(reply) => CoreInput::Uploaded {
                    op,
                    reply: Some(reply),
                    failure: None,
                },
                Err(Failure(failure)) => CoreInput::Uploaded {
                    op,
                    reply: None,
                    failure: Some(failure),
                },
            },
            Hosted::Download(op) => match binding::read_download(bytes) {
                Ok(status) => CoreInput::Downloaded {
                    op,
                    status: Some(status),
                    failure: None,
                },
                Err(Failure(failure)) => CoreInput::Downloaded {
                    op,
                    status: None,
                    failure: Some(failure),
                },
            },
            Hosted::Notify(op) => CoreInput::Notified { op },
            Hosted::Done => return None,
        })
    }

    fn perform(&mut self, effect: CoreEffect) {
        match effect {
            CoreEffect::Settle { call, answer } => {
                if let Some(pending) = self.calls.remove(&call) {
                    if pending.start && matches!(answer, CoreAnswer::Done) {
                        self.remote = RemoteState::Open;
                    }
                    pending.answer.send(match answer {
                        CoreAnswer::Failed { message } => Err(Failure(message)),
                        answer => Ok(answer),
                    });
                }
            }
            CoreEffect::Connect {
                socket,
                url,
                convex_client_header,
            } => {
                self.host(
                    binding::host_connect(socket, &url, &convex_client_header),
                    Hosted::Connect(socket),
                );
            }
            CoreEffect::Send { socket, message } => {
                self.host(binding::host_send(socket, &message), Hosted::Send(socket));
            }
            CoreEffect::Taken => {
                if let Some(taken) = self.frames.pop_front() {
                    taken.send(true);
                }
            }
            CoreEffect::Close { socket } => self.host(binding::host_close(socket), Hosted::Done),
            CoreEffect::Auth {
                op,
                force_refresh_token,
            } => self.host(binding::host_auth(force_refresh_token), Hosted::Token(op)),
            CoreEffect::Upload { op, upload } => {
                self.host(binding::host_upload(&upload), Hosted::Upload(op));
            }
            CoreEffect::Download {
                op,
                url,
                stage,
                chunk,
            } => self.host(
                binding::host_download(&url, stage, chunk),
                Hosted::Download(op),
            ),
            CoreEffect::Backoff => self.host(binding::host_backoff(), Hosted::Done),
            CoreEffect::Synced => self.host(binding::host_synced(), Hosted::Done),
            CoreEffect::Notify { op, tick } => {
                self.host(binding::host_notify(&tick), Hosted::Notify(op));
            }
            CoreEffect::Ended { failure: _ } => {
                self.remote = RemoteState::Closed;
                self.hosted.clear();
                self.frames.clear();
                if let Some(asking) = self.asking.take() {
                    asking.send(Ok(std::mem::take(&mut self.queued)));
                }
            }
        }
    }

    fn host(&mut self, call: Vec<u8>, hosted: Hosted) {
        let Some(id) = self.next_hosted.checked_add(1) else {
            self.fail(exhausted());
            return;
        };
        self.next_hosted = id;
        self.hosted.insert(id, hosted);
        self.queued.push(HostRequest { id, call });
        if let Some(asking) = self.asking.take() {
            asking.send(Ok(std::mem::take(&mut self.queued)));
        }
    }

    fn fail(&mut self, failure: Failure) {
        for (_, pending) in std::mem::take(&mut self.calls) {
            pending.answer.send(Err(failure.clone()));
        }
        if let Some(asking) = self.asking.take() {
            asking.send(Err(failure.clone()));
        }
        self.frames.clear();
        self.hosted.clear();
        self.queued.clear();
        self.state = State::Failed(failure);
    }
}

#[cold]
#[inline(never)]
pub(crate) fn closed() -> Failure {
    Failure("[convex-embedded:closed] the mobile core thread terminated".to_owned())
}

#[cold]
#[inline(never)]
pub(crate) fn unexpected() -> Failure {
    Failure("[convex-embedded:EMBEDDED_INVARIANT] the core answered another call".to_owned())
}

#[cold]
#[inline(never)]
fn exhausted() -> Failure {
    Failure(
        "[convex-embedded:EMBEDDED_INVARIANT] the mobile core call space is exhausted".to_owned(),
    )
}
