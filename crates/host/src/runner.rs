use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::mpsc::Receiver;
use std::time::Duration;

use binding::{CoreAnswer, CoreEffect, CoreInput, Failure, Reply};
use device::Core;

use crate::answer::Answer;
use crate::clock::Clock;
use crate::once::Once;
use crate::performer::{Performer, Turn};
use crate::Settled;

pub(crate) enum Event {
    Call {
        request: Vec<u8>,
        answer: Answer,
    },
    Inputs(Vec<CoreInput>),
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
    Closed(Stopped),
}

/// A close's answer, and what it answers once the thread let go of the store.
pub(crate) type Stopped = (Settled<()>, Result<(), Failure>);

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
    performer: Box<dyn Performer>,
    state: State,
    inputs: Vec<CoreInput>,
    /// The readers waiting for the core to take their socket's frame, in the order they gave it.
    frames: VecDeque<(u32, Once<bool>)>,
}

impl Runner {
    pub(crate) fn new(
        core: Core,
        events: Receiver<Event>,
        clock: Clock,
        performer: Box<dyn Performer>,
    ) -> Self {
        Self {
            core,
            clock,
            events,
            performer,
            state: State::Open,
            inputs: Vec::new(),
            frames: VecDeque::new(),
        }
    }

    /// Serves until the store has closed, answering the close it owes once the core, the
    /// performer and the inbox are dropped. A pass that panics fails the store and the next pass
    /// serves on, answering every call with the failure (`docs/laws/settlement.md`).
    pub(crate) fn serve(mut self) -> Stopped {
        let mut wake = Wake::default();
        loop {
            match catch_unwind(AssertUnwindSafe(|| self.iterate(wake))) {
                Ok(Flow::Continue(next)) => wake = next,
                Ok(Flow::Closed(stopped)) => return stopped,
                Err(_) => {
                    self.fail(panicked());
                    wake = Wake::default();
                    if let Some(stopped) = self.finish() {
                        return stopped;
                    }
                }
            }
        }
    }

    /// One pass: the first event, or the wake its core named, then every event queued behind it,
    /// each call among them answered before the turn, so a read never waits behind maintenance it
    /// did not cause; then one turn of every input they carried.
    fn iterate(&mut self, wake: Wake) -> Flow {
        let first = if wake.busy {
            self.events.try_recv().ok()
        } else {
            self.wait(wake.at)
        };
        if let Some(event) = first {
            self.receive(event);
        }
        while let Ok(event) = self.events.try_recv() {
            self.receive(event);
        }
        let wake = self.turn();
        self.finish().map_or(Flow::Continue(wake), Flow::Closed)
    }

    /// Waits for the next event, or until the instant the core named, the one timer this thread
    /// keeps for every clock of the core (sans-IO §2.6): `None` means the time came.
    fn wait(&mut self, at: Option<f64>) -> Option<Event> {
        let delay = match (at, self.clock.read()) {
            (Some(at), Ok(now)) => {
                Duration::try_from_secs_f64((at - now.mono_ms()).max(0.0) / 1_000.0).ok()
            }
            (_, Err(failure)) => {
                self.fail(failure);
                None
            }
            (None, Ok(_)) => None,
        };
        let Some(delay) = delay else {
            return self.events.recv().ok();
        };
        self.events.recv_timeout(delay).ok()
    }

    fn receive(&mut self, event: Event) {
        if let Err(failure) = self.clock.read() {
            self.fail(failure);
        }
        match event {
            Event::Call { request, answer } => answer.send(match &self.state {
                State::Open => self.core.call(self.clock.last, &request).join(),
                State::Failed(failure) => Reply::failed(failure),
                State::Stopping(_) | State::Stopped { .. } => Reply::failed(&closed()),
            }),
            Event::Inputs(inputs) => {
                if matches!(self.state, State::Open | State::Stopping(_)) {
                    self.inputs.extend(inputs);
                }
            }
            Event::Frame {
                socket,
                text,
                taken,
            } => {
                if !matches!(self.state, State::Open | State::Stopping(_)) || !self.core.reading() {
                    taken.send(false);
                    return;
                }
                self.frames.push_back((socket, taken));
                self.inputs.push(CoreInput::Frame { socket, text });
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
                    self.inputs.push(CoreInput::Close { call: 0 });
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
        if !matches!(self.state, State::Open | State::Stopping(_)) {
            return Wake::default();
        }
        if let Err(failure) = self.clock.read() {
            self.fail(failure);
            return Wake::default();
        }
        let inputs = std::mem::take(&mut self.inputs);
        let reply = self.core.run(self.clock.last, inputs);
        let mut effects = Vec::new();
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
                effects.push((Some(effect), start..reply.len() - input.rest().len()));
            }
            Ok(Wake { busy, at })
        });
        let wake = match answered {
            Ok(wake) => wake,
            Err(failure) => {
                self.fail(failure);
                return Wake::default();
            }
        };
        let mut performed = false;
        for (effect, _) in &mut effects {
            match effect.take() {
                Some(CoreEffect::Taken { socket }) => self.taken(socket),
                Some(CoreEffect::Settle { call: 0, answer }) => self.stopped(answer),
                other => {
                    performed |= other.is_some();
                    *effect = other;
                }
            }
        }
        if !self.core.reading() {
            self.frames.clear();
        }
        if performed {
            self.performer.perform(Turn { reply, effects });
        }
        wake
    }

    /// Releases the oldest reader waiting on `socket`'s frame: the core took it.
    fn taken(&mut self, socket: u32) {
        if let Some(at) = self.frames.iter().position(|(held, _)| *held == socket) {
            if let Some((_, taken)) = self.frames.remove(at) {
                taken.send(true);
            }
        }
    }

    fn stopped(&mut self, answer: CoreAnswer) {
        let state = std::mem::replace(&mut self.state, State::Open);
        self.state = match state {
            State::Stopping(waiting) => State::Stopped {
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

    /// Once the store stopped: closes the core, and answers what the close owes.
    fn finish(&mut self) -> Option<Stopped> {
        let (answer, result) = match std::mem::replace(&mut self.state, State::Open) {
            State::Stopped { answer, result } => (answer, result),
            state => {
                self.state = state;
                return None;
            }
        };
        self.frames.clear();
        let closed = match catch_unwind(AssertUnwindSafe(|| self.core.close(self.clock.last))) {
            Ok(closed) => closed.map_err(Failure::from),
            Err(_) => Err(panicked()),
        };
        Some((answer, closed.and(result)))
    }

    fn fail(&mut self, failure: Failure) {
        if !matches!(self.state, State::Failed(_)) {
            self.performer.failed(&failure);
        }
        self.frames.clear();
        self.inputs.clear();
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
    Failure::coded("EMBEDDED_STORE_ENDED", "the store's host thread has ended")
}

#[cold]
#[inline(never)]
fn panicked() -> Failure {
    Failure::coded("EMBEDDED_INVARIANT", "the store's host thread panicked")
}

#[cold]
#[inline(never)]
fn unexpected() -> Failure {
    Failure::coded("EMBEDDED_INVARIANT", "the core answered another call")
}
