use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::{Receiver, RecvTimeoutError, TryRecvError};
use std::time::Duration;

use binding::{CoreAnswer, CoreEffect, CoreInput, Failure, Reply};
use device::Core;

use crate::answer::Answer;
use crate::clock::Clock;
use crate::once::Once;

pub(crate) type Settled<T> = Once<Result<T, Failure>>;

pub(crate) enum Event {
    Call {
        request: Vec<u8>,
        answer: Answer,
    },
    Give {
        inputs: Vec<u8>,
        answer: Settled<()>,
    },
    Frame {
        socket: u32,
        text: String,
        taken: Once<bool>,
    },
    /// The platform's network went up or down.
    Network {
        online: bool,
    },
    Next(Settled<Option<Vec<u8>>>),
    Chunk {
        op: u32,
        index: u32,
        out: Vec<u8>,
        answer: Once<Result<(bool, Vec<u8>), Failure>>,
    },
    Close(Settled<()>),
}

/// What the core's last turn left owed: more work now (`busy`), or, once idle, the monotonic
/// instant in milliseconds the core asks to be woken at.
#[derive(Clone, Copy, Default)]
struct Wake {
    busy: bool,
    at: Option<f64>,
}

enum Flow {
    Continue(Wake),
    Closed,
    Ended,
}

enum State {
    Open,
    Failed(Failure),
    Stopping(Settled<()>),
    Stopped {
        answer: Settled<()>,
        result: Result<(), Failure>,
    },
}

pub(crate) struct Runner {
    core: Core,
    clock: Clock,
    events: Receiver<Event>,
    state: State,
    inputs: Vec<u8>,
    native: Option<CoreInput>,
    backlog: VecDeque<Event>,
    giving: Option<Settled<()>>,
    queued: VecDeque<Vec<u8>>,
    asking: Option<Settled<Option<Vec<u8>>>>,
    frames: VecDeque<(u32, Once<bool>)>,
}

impl Runner {
    pub(crate) fn new(core: Core, events: Receiver<Event>, clock: Clock) -> Self {
        Self {
            core,
            clock,
            events,
            state: State::Open,
            inputs: Vec::new(),
            native: None,
            backlog: VecDeque::new(),
            giving: None,
            queued: VecDeque::new(),
            asking: None,
            frames: VecDeque::new(),
        }
    }

    pub(crate) fn serve(mut self) {
        let mut wake = Wake::default();
        loop {
            match catch_unwind(AssertUnwindSafe(|| self.iterate(wake))) {
                Ok(Flow::Continue(next)) => wake = next,
                Ok(Flow::Closed) => return,
                Ok(Flow::Ended) => break,
                Err(_) => {
                    self.fail(panicked());
                    wake = Wake::default();
                    let state = std::mem::replace(&mut self.state, State::Open);
                    match state {
                        State::Stopped { answer, result } => {
                            answer.send(result);
                            return;
                        }
                        state => self.state = state,
                    }
                }
            }
        }
        catch_unwind(AssertUnwindSafe(|| self.core.close(self.clock.last).ok())).ok();
    }

    fn iterate(&mut self, wake: Wake) -> Flow {
        if self.backlog.is_empty() {
            match self.events.try_recv() {
                Ok(event) => self.backlog.push_back(event),
                Err(TryRecvError::Disconnected) => return Flow::Ended,
                Err(TryRecvError::Empty) if wake.busy => {}
                Err(TryRecvError::Empty) => match self.wait(wake.at) {
                    Ok(Some(event)) => self.backlog.push_back(event),
                    Ok(None) => {}
                    Err(()) => return Flow::Ended,
                },
            }
            while let Ok(event) = self.events.try_recv() {
                self.backlog.push_back(event);
            }
        }
        // The events queued when this pass began are answered before its turn, so a read never
        // waits behind maintenance it did not cause; later arrivals wait for the next pass, so a
        // steady stream of reads cannot starve the turn.
        while !self.ready() {
            let Some(event) = self.backlog.pop_front() else {
                break;
            };
            self.receive(event);
        }
        let wake = self.turn();
        if self.finish() {
            Flow::Closed
        } else {
            Flow::Continue(wake)
        }
    }

    /// Waits for the next event, or until the instant the core named, the one timer this thread
    /// keeps for every clock of the core (sans-IO §2.6): `None` means the time came.
    fn wait(&mut self, at: Option<f64>) -> Result<Option<Event>, ()> {
        let delay = match (at, self.clock.read()) {
            (Some(at), Ok(now)) => Some((at - now.mono_ms()).max(0.0)),
            (_, Err(failure)) => {
                self.fail(failure);
                None
            }
            (None, Ok(_)) => None,
        };
        let Some(delay) = delay else {
            return self.events.recv().map(Some).map_err(|_| ());
        };
        match self
            .events
            .recv_timeout(Duration::from_secs_f64(delay / 1_000.0))
        {
            Ok(event) => Ok(Some(event)),
            Err(RecvTimeoutError::Timeout) => Ok(None),
            Err(RecvTimeoutError::Disconnected) => Err(()),
        }
    }

    fn receive(&mut self, event: Event) {
        if let Err(failure) = self.clock.read() {
            self.fail(failure);
        }
        self.event(event);
    }

    fn ready(&self) -> bool {
        self.giving.is_some() || !self.inputs.is_empty() || self.native.is_some()
    }

    fn event(&mut self, event: Event) {
        match event {
            Event::Call { request, answer } => answer.send(match &self.state {
                State::Open => self.core.call(self.clock.last, &request).join(),
                State::Failed(failure) => Reply::failed(failure.clone()),
                State::Stopping(_) | State::Stopped { .. } => Reply::failed(closed()),
            }),
            Event::Give { inputs, answer } => match &self.state {
                State::Failed(failure) => answer.send(Err(failure.clone())),
                State::Stopped { .. } => answer.send(Err(closed())),
                State::Open | State::Stopping(_) => {
                    self.inputs = inputs;
                    self.giving = Some(answer);
                }
            },
            Event::Frame {
                socket,
                text,
                taken,
            } => {
                if matches!(self.state, State::Failed(_) | State::Stopped { .. }) {
                    taken.send(false);
                } else {
                    if self.core.reading() {
                        self.frames.push_back((socket, taken));
                    } else {
                        taken.send(false);
                    }
                    self.native = Some(CoreInput::Frame { socket, text });
                }
            }
            Event::Network { online } => {
                if matches!(self.state, State::Open | State::Stopping(_)) {
                    self.native = Some(CoreInput::Network { online });
                }
            }
            Event::Next(next) => match &self.state {
                State::Failed(failure) => next.send(Err(failure.clone())),
                _ if self.asking.is_some() => next.send(Err(duplicate_reader())),
                _ => match self.queued.pop_front() {
                    Some(reply) => next.send(Ok(Some(reply))),
                    None => self.asking = Some(next),
                },
            },
            Event::Chunk {
                op,
                index,
                mut out,
                answer,
            } => {
                let read = match &self.state {
                    State::Failed(failure) => Err(failure.clone()),
                    State::Stopped { .. } => Err(closed()),
                    State::Open | State::Stopping(_) => self
                        .core
                        .transfer(self.clock.last, op, index, &mut out)
                        .map_err(Failure::from),
                };
                answer.send(read.map(|read| (read, out)));
            }
            Event::Close(answer) => match &self.state {
                State::Open => {
                    self.state = State::Stopping(answer);
                    self.native = Some(CoreInput::Close { call: 0 });
                }
                State::Failed(failure) => {
                    self.state = State::Stopped {
                        answer,
                        result: Err(failure.clone()),
                    };
                }
                State::Stopping(_) | State::Stopped { .. } => answer.send(Err(closed())),
            },
        }
    }

    fn turn(&mut self) -> Wake {
        if matches!(self.state, State::Failed(_) | State::Stopped { .. }) {
            return Wake::default();
        }
        if let Err(failure) = self.clock.read() {
            self.fail(failure);
            return Wake::default();
        }
        let mut reply = if let Some(input) = self.native.take() {
            self.core.run(self.clock.last, vec![input])
        } else {
            let inputs = std::mem::take(&mut self.inputs);
            self.core.exchange(self.clock.last, &inputs)
        };
        let mut effects = Vec::new();
        let mut omitted = Vec::new();
        let answered = Reply::decode(&reply, &mut |input| {
            let busy = input.bool()?;
            let at = if input.bool()? {
                Some(input.f64()?)
            } else {
                None
            };
            while !input.rest().is_empty() {
                let start = reply.len() - input.rest().len();
                let effect = CoreEffect::decode(input)?;
                if matches!(
                    effect,
                    CoreEffect::Taken { .. } | CoreEffect::Settle { call: 0, .. }
                ) {
                    omitted.push((start, reply.len() - input.rest().len()));
                }
                effects.push(effect);
            }
            Ok(Wake { busy, at })
        });
        match answered {
            Ok(wake) => {
                let publish = effects.len() != omitted.len();
                for effect in effects {
                    match effect {
                        CoreEffect::Taken { socket } => {
                            if let Some(at) =
                                self.frames.iter().position(|(held, _)| *held == socket)
                            {
                                if let Some((_, taken)) = self.frames.remove(at) {
                                    taken.send(true);
                                }
                            }
                        }
                        CoreEffect::Ended { .. } => self.frames.clear(),
                        CoreEffect::Settle { call: 0, answer } => self.stopped(answer),
                        _ => {}
                    }
                }
                if publish {
                    Self::retained(&mut reply, &omitted);
                    if let Some(asking) = self.asking.take() {
                        asking.send(Ok(Some(reply)));
                    } else {
                        self.queued.push_back(reply);
                    }
                }
                if let Some(giving) = self.giving.take() {
                    giving.send(Ok(()));
                }
                wake
            }
            Err(failure) => {
                self.fail(failure);
                Wake::default()
            }
        }
    }

    // Native frame acknowledgements and the owner's shutdown answer never cross JavaScript.
    fn retained(reply: &mut Vec<u8>, omitted: &[(usize, usize)]) {
        let mut from = 0;
        let mut kept = 0;
        for &(start, end) in omitted {
            if kept != from {
                reply.copy_within(from..start, kept);
            }
            kept += start - from;
            from = end;
        }
        let remaining = reply.len() - from;
        if kept != from {
            reply.copy_within(from.., kept);
        }
        reply.truncate(kept + remaining);
    }

    fn stopped(&mut self, answer: CoreAnswer) {
        let state = std::mem::replace(&mut self.state, State::Open);
        self.state = match state {
            State::Stopping(waiting) => State::Stopped {
                answer: waiting,
                result: match answer {
                    CoreAnswer::Done => Ok(()),
                    CoreAnswer::Failed { message } => Err(Failure(message)),
                    _ => Err(unexpected()),
                },
            },
            state => state,
        };
    }

    fn finish(&mut self) -> bool {
        if !matches!(self.state, State::Stopped { .. }) {
            return false;
        }
        let state = std::mem::replace(&mut self.state, State::Open);
        if let State::Stopped { answer, result } = state {
            self.frames.clear();
            if let Some(asking) = self.asking.take() {
                asking.send(Ok(None));
            }
            let closed = match catch_unwind(AssertUnwindSafe(|| self.core.close(self.clock.last))) {
                Ok(closed) => closed.map_err(Failure::from),
                Err(_) => Err(panicked()),
            };
            answer.send(closed.and(result));
        }
        true
    }

    fn fail(&mut self, failure: Failure) {
        if let Some(giving) = self.giving.take() {
            giving.send(Err(failure.clone()));
        }
        if let Some(asking) = self.asking.take() {
            asking.send(Err(failure.clone()));
        }
        self.frames.clear();
        self.queued.clear();
        let state = std::mem::replace(&mut self.state, State::Failed(failure.clone()));
        match state {
            State::Stopping(answer) | State::Stopped { answer, .. } => {
                self.state = State::Stopped {
                    answer,
                    result: Err(failure),
                };
            }
            State::Open | State::Failed(_) => {}
        }
    }
}

#[cold]
#[inline(never)]
pub(crate) fn closed() -> Failure {
    Failure("[convex-embedded:EMBEDDED_STORE_ENDED] the mobile core thread terminated".to_owned())
}

#[cold]
#[inline(never)]
fn panicked() -> Failure {
    Failure("[convex-embedded:EMBEDDED_INVARIANT] the mobile core thread panicked".to_owned())
}

#[cold]
#[inline(never)]
fn unexpected() -> Failure {
    Failure("[convex-embedded:EMBEDDED_INVARIANT] the core answered another call".to_owned())
}

#[cold]
#[inline(never)]
fn duplicate_reader() -> Failure {
    Failure(
        "[convex-embedded:EMBEDDED_INVARIANT] a mobile core effect reader is already waiting"
            .to_owned(),
    )
}
