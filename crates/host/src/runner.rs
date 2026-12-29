use std::borrow::Cow;
use std::collections::VecDeque;
use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;
use std::sync::mpsc::Receiver;
use std::time::Duration;

use binding::{CoreAnswer, CoreEffect, CoreInput, Failure, Reply};
use kernel::Core;

use crate::Settled;
use crate::answer::Answer;
use crate::clock::Clock;
use crate::once::Once;
use crate::performer::{Performer, Turn};

pub(crate) enum Event {
    Call {
        request: Vec<u8>,
        answer: Answer,
    },
    Inputs(Vec<CoreInput<'static>>),
    Frame {
        socket: u32,
        text: String,
        taken: Once<bool>,
    },
    Chunk {
        op: u32,
        index: u32,
        out: Vec<u8>,
        answer: Once<Result<(bool, Vec<u8>), Failure>>,
    },
    Close(Settled<()>),
    /// docs/spec/runtime/host.yaml, Apart
    #[cfg(feature = "endpoint")]
    Resolved(crate::endpoint::Resolved),
    /// docs/spec/storage/owner.yaml, Suspended
    Suspend(Settled<()>),
    Resume(Settled<()>),
    /// docs/spec/runtime/host.yaml, Synced
    Synced,
    /// docs/spec/storage/end.md, Unwind; docs/spec/runtime/host.yaml, Peered
    #[cfg(feature = "counters")]
    Bench(Bench),
}

/// docs/spec/storage/end.md, Unwind; docs/spec/runtime/host.yaml, Peered
#[cfg(feature = "counters")]
pub(crate) enum Bench {
    /// docs/spec/storage/end.md, Unwind
    PanicNext,
    /// docs/spec/storage/end.md, Corrupt
    Corrupt,
    /// docs/spec/runtime/kernel.yaml, Supervised
    Stall(Settled<Option<String>>),
    /// docs/spec/runtime/host.yaml, Peered
    Peered(Settled<crate::peer::Peered>),
}

/// docs/spec/runtime/host.yaml, Loop
#[derive(Clone, Copy, Default)]
enum Wake {
    Now,
    At(f64),
    #[default]
    Idle,
}

enum Flow {
    Continue(Wake),
    Closed(Stopped),
    /// docs/spec/runtime/host.yaml, Failed
    Lost(Failure),
}

/// docs/spec/runtime/host.yaml, Closed
pub(crate) type Stopped = (Settled<()>, Result<(), Failure>);

enum State {
    Open,
    Failed(Failure),
    Fenced(Settled<()>),
    Stopped {
        answer: Settled<()>,
        result: Result<(), Failure>,
    },
}

/// docs/spec/runtime/host.yaml, Loop
pub(crate) struct Wait {
    poll: mio::Poll,
    polled: mio::Events,
}

/// docs/spec/runtime/host.yaml, Loop
const INBOX: mio::Token = mio::Token(0);

/// docs/spec/runtime/host.yaml, Loop
const READINESS: usize = 5;

impl Wait {
    pub(crate) fn open() -> Result<(Self, Arc<mio::Waker>), Failure> {
        let poll = mio::Poll::new().map_err(|error| unpolled(&error))?;
        let waker = mio::Waker::new(poll.registry(), INBOX).map_err(|error| unpolled(&error))?;
        Ok((
            Self {
                poll,
                polled: mio::Events::with_capacity(READINESS),
            },
            Arc::new(waker),
        ))
    }
}

pub(crate) struct Runner {
    core: Core,
    clock: Clock,
    events: Receiver<Event>,
    wait: Wait,
    performer: Box<dyn Performer>,
    state: State,
    inputs: Vec<CoreInput<'static>>,
    /// docs/spec/runtime/host.yaml, Framed
    frames: VecDeque<(u32, Once<bool>)>,
    #[cfg(feature = "endpoint")]
    peer: crate::peer::Peer,
}

impl Runner {
    pub(crate) fn new(
        core: Core,
        events: Receiver<Event>,
        wait: Wait,
        clock: Clock,
        performer: Box<dyn Performer>,
        #[cfg(feature = "endpoint")] peer: crate::peer::Peer,
    ) -> Self {
        Self {
            #[cfg(feature = "endpoint")]
            peer,
            core,
            clock,
            events,
            wait,
            performer,
            state: State::Open,
            inputs: Vec::new(),
            frames: VecDeque::new(),
        }
    }

    /// docs/spec/runtime/host.yaml, Failed
    pub(crate) fn serve(mut self) -> Option<Stopped> {
        let mut wake = Wake::default();
        loop {
            match catch_unwind(AssertUnwindSafe(|| self.iterate(wake))) {
                Ok(Flow::Continue(next)) => wake = next,
                Ok(Flow::Closed(stopped)) => return Some(stopped),
                Ok(Flow::Lost(failure)) => {
                    self.fail(failure);
                    if let Some(stopped) = self.finish() {
                        return Some(stopped);
                    }
                    #[expect(
                        clippy::unused_result_ok,
                        reason = "the store already failed with the wait's failure, and nothing is left to answer how its close ended"
                    )]
                    catch_unwind(AssertUnwindSafe(|| self.core.close(self.clock.last))).ok();
                    return None;
                }
                Err(_) => {
                    self.fail(panicked());
                    wake = Wake::default();
                    if let Some(stopped) = self.finish() {
                        return Some(stopped);
                    }
                }
            }
        }
    }

    /// docs/spec/runtime/host.yaml, Loop; docs/spec/storage/maintenance.md, Behind
    fn iterate(&mut self, wake: Wake) -> Flow {
        let waited = match wake {
            Wake::Now => Ok(self.events.try_recv().ok()),
            Wake::At(at) => self.wait(Some(at)),
            Wake::Idle => self.wait(None),
        };
        let first = match waited {
            Ok(event) => event,
            Err(failure) => return Flow::Lost(failure),
        };
        let mut suspend = first.and_then(|event| self.receive(event));
        while suspend.is_none()
            && let Ok(event) = self.events.try_recv()
        {
            suspend = self.receive(event);
        }
        let mut wake = self.turn();
        if let Some(answer) = suspend {
            match self.suspended(answer) {
                Ok(resumed) => wake = resumed.unwrap_or(wake),
                Err(failure) => return Flow::Lost(failure),
            }
        }
        self.finish().map_or(Flow::Continue(wake), Flow::Closed)
    }

    /// docs/spec/runtime/host.yaml, Leased
    fn suspended(&mut self, answer: Settled<()>) -> Result<Option<Wake>, Failure> {
        if let Err(error) = self.core.suspend() {
            answer.send(Err(error.into()));
            return Ok(None);
        }
        answer.send(Ok(()));
        let mut held = Vec::new();
        let resumed = loop {
            match self.wait(None)? {
                Some(Event::Resume(answer)) => break Some(answer),
                Some(Event::Suspend(answer)) => answer.send(Ok(())),
                Some(close @ Event::Close(_)) => {
                    held.push(close);
                    break None;
                }
                Some(event) => held.push(event),
                None => {}
            }
        };
        if let Err(failure) = self.clock.read() {
            self.fail(failure);
        }
        let taken = self.core.resume().map_err(Failure::from);
        if let Err(failure) = &taken {
            self.fail(failure.clone());
        }
        if let Some(answer) = resumed {
            answer.send(taken);
        }
        for event in held {
            if let Some(answer) = self.receive(event) {
                answer.send(Ok(()));
            }
        }
        Ok(Some(Wake::Now))
    }

    /// docs/spec/runtime/host.yaml, Loop
    fn wait(&mut self, at: Option<f64>) -> Result<Option<Event>, Failure> {
        loop {
            if let Ok(event) = self.events.try_recv() {
                return Ok(Some(event));
            }
            let delay = match (at, self.clock.read()) {
                (Some(at), Ok(now)) => {
                    let delay =
                        Duration::try_from_secs_f64((at - now.mono_ms()).max(0.0) / 1_000.0).ok();
                    if delay == Some(Duration::ZERO) {
                        return Ok(None);
                    }
                    delay
                }
                (_, Err(failure)) => {
                    self.fail(failure);
                    None
                }
                (None, Ok(_)) => None,
            };
            #[cfg(feature = "endpoint")]
            let delay = self.peer.delay(delay);
            match self.wait.poll.poll(&mut self.wait.polled, delay) {
                Ok(()) if self.wait.polled.is_empty() && delay.is_some() => {
                    return Ok(self.events.try_recv().ok());
                }
                #[cfg(feature = "endpoint")]
                Ok(()) if self.peer.ready(&self.wait.polled) => return Ok(None),
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::Interrupted => {}
                Err(error) => return Err(unpolled(&error)),
            }
        }
    }

    /// docs/spec/runtime/host.yaml, Leased
    fn receive(&mut self, event: Event) -> Option<Settled<()>> {
        if let Err(failure) = self.clock.read() {
            self.fail(failure);
        }
        match event {
            Event::Call { request, answer } => answer.send(match &self.state {
                State::Open => self.core.call(self.clock.last, &request),
                State::Failed(failure) => Reply::failed(failure).into(),
                State::Fenced(_) | State::Stopped { .. } => Reply::failed(&closed()).into(),
            }),
            Event::Inputs(inputs) => {
                if matches!(self.state, State::Open | State::Fenced(_)) {
                    self.inputs.extend(inputs);
                }
            }
            Event::Frame {
                socket,
                text,
                taken,
            } => {
                if !matches!(self.state, State::Open | State::Fenced(_)) || !self.core.reading() {
                    taken.send(false);
                    return None;
                }
                self.frames.push_back((socket, taken));
                self.inputs.push(CoreInput::Frame {
                    socket,
                    text: Cow::Owned(text),
                });
            }
            Event::Chunk {
                op,
                index,
                mut out,
                answer,
            } => {
                let read = match &self.state {
                    State::Failed(failure) => Err(failure.clone()),
                    State::Stopped { .. } => Err(closed()),
                    State::Open | State::Fenced(_) => self
                        .core
                        .transfer(self.clock.last, op, index, &mut out)
                        .map_err(Failure::from),
                };
                answer.send(read.map(|read| (read, out)));
            }
            Event::Close(answer) => match &self.state {
                State::Open => {
                    self.state = State::Fenced(answer);
                    self.inputs.push(CoreInput::Close { call: 0 });
                }
                State::Failed(failure) => {
                    self.state = State::Stopped {
                        answer,
                        result: Err(failure.clone()),
                    };
                }
                State::Fenced(_) | State::Stopped { .. } => answer.send(Err(closed())),
            },
            Event::Suspend(answer) => match &self.state {
                State::Open => return Some(answer),
                State::Failed(failure) => answer.send(Err(failure.clone())),
                State::Fenced(_) | State::Stopped { .. } => answer.send(Err(closed())),
            },
            Event::Resume(answer) => answer.send(Ok(())),
            Event::Synced => {}
            #[cfg(feature = "endpoint")]
            Event::Resolved(addresses) => self.peer.resolved(self.wait.poll.registry(), addresses),
            #[cfg(feature = "counters")]
            Event::Bench(Bench::PanicNext) => self.core.panic_next(),
            #[cfg(feature = "counters")]
            Event::Bench(Bench::Corrupt) => self.core.corrupted(),
            #[cfg(feature = "counters")]
            Event::Bench(Bench::Stall(answer)) => answer.send(Ok(self.core.stall())),
            #[cfg(feature = "counters")]
            Event::Bench(Bench::Peered(answer)) => answer.send(Ok(self.peer.peered())),
        }
        None
    }

    fn turn(&mut self) -> Wake {
        if !matches!(self.state, State::Open | State::Fenced(_)) {
            return Wake::default();
        }
        if let Err(failure) = self.clock.read() {
            self.fail(failure);
            return Wake::default();
        }
        #[cfg(feature = "endpoint")]
        self.peer.turn(self.wait.poll.registry(), &mut self.inputs);
        let inputs = std::mem::take(&mut self.inputs);
        let reply = self.core.run(self.clock.last, inputs);
        let mut turn = match Turn::read(reply) {
            Ok(turn) => turn,
            Err(failure) => {
                self.fail(failure);
                return Wake::default();
            }
        };
        turn.sealed = self.core.sealed();
        let writes = self.core.took();
        if writes > 0 {
            turn.took(writes);
        }
        let mut wake = match (turn.busy, turn.at) {
            (true, _) => Wake::Now,
            (false, Some(at)) => Wake::At(at),
            (false, None) => Wake::Idle,
        };
        #[cfg(feature = "endpoint")]
        let mut platform = Vec::new();
        for effect in turn.answered() {
            match effect {
                CoreEffect::Taken { socket } => {
                    if !self.taken(socket) {
                        turn.pass(&CoreEffect::Taken { socket });
                    }
                }
                CoreEffect::Settle { call: 0, answer } => self.stopped(answer),
                #[cfg(feature = "endpoint")]
                effect => {
                    let seed = self.core.seed().map(seal::Seed::bytes);
                    let registry = self.wait.poll.registry();
                    self.peer
                        .perform(registry, effect, seed, &mut self.inputs, &mut platform);
                }
                #[cfg(not(feature = "endpoint"))]
                _ => {}
            }
        }
        #[cfg(feature = "endpoint")]
        for effect in &platform {
            turn.perform(effect);
        }
        #[cfg(feature = "endpoint")]
        self.peer.turn(self.wait.poll.registry(), &mut self.inputs);
        if !self.inputs.is_empty() {
            wake = Wake::Now;
        }
        if !self.core.reading() {
            self.frames.clear();
        }
        #[cfg(feature = "diagnostics")]
        {
            crate::tally::pass();
            if turn.owed() {
                crate::tally::turn(turn.len());
            }
        }
        if turn.owed()
            && let Err(failure) = self.performer.perform(turn)
        {
            self.fail(failure);
            return Wake::default();
        }
        wake
    }

    /// docs/spec/runtime/host.yaml, Framed
    fn taken(&mut self, socket: u32) -> bool {
        let Some(at) = self.frames.iter().position(|(held, _)| *held == socket) else {
            return false;
        };
        if let Some((_, taken)) = self.frames.remove(at) {
            taken.send(true);
        }
        true
    }

    fn stopped(&mut self, answer: CoreAnswer) {
        let state = std::mem::replace(&mut self.state, State::Open);
        self.state = match state {
            State::Fenced(waiting) => State::Stopped {
                answer: waiting,
                result: match answer {
                    CoreAnswer::Done => Ok(()),
                    CoreAnswer::Failed { failure } => Err(failure),
                    _ => Err(unexpected()),
                },
            },
            state => state,
        };
    }

    /// docs/spec/runtime/host.yaml, Closed
    fn finish(&mut self) -> Option<Stopped> {
        let (answer, result) = match std::mem::replace(&mut self.state, State::Open) {
            State::Stopped { answer, result } => (answer, result),
            state => {
                self.state = state;
                return None;
            }
        };
        self.release();
        let closed = match catch_unwind(AssertUnwindSafe(|| {
            let closed = self.core.close(self.clock.last);
            // docs/spec/runtime/kernel.yaml, Freed
            self.turn();
            closed
        })) {
            Ok(closed) => closed.map_err(Failure::from),
            Err(_) => Err(panicked()),
        };
        Some((answer, closed.and(result)))
    }

    /// docs/spec/sync/peers.yaml, Connection
    fn release(&mut self) {
        self.frames.clear();
        #[cfg(feature = "endpoint")]
        drop(self.peer.stop(self.wait.poll.registry()));
    }

    fn fail(&mut self, failure: Failure) {
        if !matches!(self.state, State::Failed(_)) {
            self.performer.failed(&failure);
        }
        self.release();
        self.inputs.clear();
        let state = std::mem::replace(&mut self.state, State::Failed(failure.clone()));
        match state {
            State::Fenced(answer) | State::Stopped { answer, .. } => {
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
#[optimize(size)]
#[inline(never)]
pub(crate) fn closed() -> Failure {
    Failure::from(storage::StorageError::Closed)
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unpolled(cause: &std::io::Error) -> Failure {
    Failure::coded(
        "EMBEDDED_INVARIANT",
        format!("the store's host thread could not wait: {cause}"),
    )
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn panicked() -> Failure {
    Failure::coded("EMBEDDED_INVARIANT", "the store's host thread panicked")
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unexpected() -> Failure {
    Failure::coded("EMBEDDED_INVARIANT", "the core answered another call")
}
