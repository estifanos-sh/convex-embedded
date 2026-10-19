//! The replication client on the core's thread: the driver, the inputs that wait for the store's
//! gate, and the frames that wait for the driver's credit. Every effect the driver answers with is
//! released through the outbox, in order; the host performs it and hands back its completion.

use std::collections::VecDeque;
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::sync::Arc;

use binding::{CoreAnswer, CoreEffect, CoreInput, Failure, RemoteOptions, Upload, UploadReply};
use remote::{
    AcceptedIdentity, Answered, Command, Effect, Input, Operations, RemoteConfig, RemoteDriver,
    RemoteExit, RemoteScope, Wake,
};
use storage::EmbeddedStore;
use value::{Entropy, Time};

use crate::direct::Direct;
use crate::outbox::Outbox;
use crate::watches::Watches;

/// The call id of a stop no host asked: its answer settles nothing.
pub(crate) const NOBODY: u64 = u64::MAX;

pub(crate) struct Client {
    driver: RemoteDriver,
    arrived: u64,
    waiting: VecDeque<(u64, Input)>,
    frames: VecDeque<(u64, u32, String)>,
    state: State,
    /// The token provider the session authenticates with.
    provider: Option<u32>,
    /// The identities the deployment accepted since the core last took them.
    accepted: Vec<AcceptedIdentity>,
}

/// Where the driver stands: running, asked to stop by the host's call, ended on its own (its calls
/// answer how until the host stops it), or ended by the host's stop.
#[derive(Clone, Copy, PartialEq, Eq)]
enum State {
    Running,
    Stopping,
    Ended,
    Stopped,
}

impl Client {
    pub(crate) fn open(
        options: RemoteOptions,
        store: Arc<EmbeddedStore>,
        entropy: Entropy,
        now: Time,
        operations: &mut Operations,
    ) -> Result<Self, Failure> {
        let provider = options.provider;
        let config = RemoteConfig::try_from(options)?;
        Ok(Self {
            driver: RemoteDriver::open(
                config,
                Direct::new(store),
                entropy,
                now,
                std::mem::take(operations),
            ),
            arrived: 0,
            waiting: VecDeque::new(),
            frames: VecDeque::new(),
            state: State::Running,
            provider,
            accepted: Vec::new(),
        })
    }

    pub(crate) const fn provider(&self) -> Option<u32> {
        self.provider
    }

    /// The identities the deployment accepted since the last call.
    pub(crate) fn accepted(&mut self) -> Vec<AcceptedIdentity> {
        std::mem::take(&mut self.accepted)
    }

    pub(crate) fn ended(&self) -> bool {
        matches!(self.state, State::Ended | State::Stopped)
    }

    pub(crate) const fn operations(&self) -> &Operations {
        self.driver.operations()
    }

    pub(crate) const fn operations_mut(&mut self) -> &mut Operations {
        self.driver.operations_mut()
    }

    pub(crate) fn retire(self) -> Operations {
        self.driver.retire()
    }

    /// The earliest instant one of the driver's clocks comes due at.
    pub(crate) fn wake(&self) -> Option<Wake> {
        self.driver.wake()
    }

    /// Whether the host's stop has ended the driver, so the core lets it go.
    pub(crate) fn closed(&self) -> bool {
        self.state == State::Stopped
    }

    pub(crate) fn stop(&mut self, call: u64) {
        if !self.ended() {
            self.state = State::Stopping;
        }
        self.wait(Input::Call {
            call,
            command: Command::Close,
        });
    }

    /// Queues one of the host's inputs for the driver's next run.
    pub(crate) fn give(&mut self, input: CoreInput) {
        let input = match input {
            CoreInput::Frame { socket, text } => {
                self.arrived += 1;
                self.frames.push_back((self.arrived, socket, text));
                return;
            }
            CoreInput::Pull {
                call,
                local_progress,
            } => Input::Call {
                call: u64::from(call),
                command: Command::Pull { local_progress },
            },
            CoreInput::Identity { call } => Input::Call {
                call: u64::from(call),
                command: Command::Identity,
            },
            CoreInput::Connected { socket, failure } => Input::Connected {
                socket,
                result: failure.map_or(Ok(()), Err),
            },
            CoreInput::Closed { socket, reason } => Input::Closed { socket, reason },
            CoreInput::Token { op, token, failure } => Input::Token {
                op,
                result: failure.map_or(Ok(token), Err),
            },
            CoreInput::Uploaded { op, reply, failure } => Input::Uploaded {
                op,
                result: uploaded(reply, failure),
            },
            CoreInput::Downloaded {
                op,
                status,
                failure,
            } => Input::Downloaded {
                op,
                result: match (status, failure) {
                    (Some(status), None) => Ok(status),
                    (_, failure) => Err(failure.unwrap_or_default()),
                },
            },
            CoreInput::Notified { op } => Input::Notified { op },
            CoreInput::Network { online } => Input::Network(online),
            CoreInput::Start { .. }
            | CoreInput::Stop { .. }
            | CoreInput::Flush { .. }
            | CoreInput::Fence { .. }
            | CoreInput::Reset { .. }
            | CoreInput::Close { .. }
            | CoreInput::Auth { .. }
            | CoreInput::Watch { .. }
            | CoreInput::Unwatch { .. }
            | CoreInput::Scoped { .. }
            | CoreInput::Commit { .. }
            | CoreInput::Call { .. }
            | CoreInput::Install { .. }
            | CoreInput::Fetched { .. }
            | CoreInput::Abandon { .. }
            | CoreInput::Jobs { .. }
            | CoreInput::Url { .. }
            | CoreInput::Stage { .. }
            | CoreInput::Write { .. }
            | CoreInput::Open { .. }
            | CoreInput::Delete { .. }
            | CoreInput::Release { .. }
            | CoreInput::Retire { .. } => return,
        };
        self.wait(input);
    }

    /// Hands the driver what moved in the watches' hosted scope, and the pull that lines its pages
    /// up with it.
    pub(crate) fn scope(&mut self, scope: RemoteScope) {
        self.wait(Input::Call {
            call: NOBODY,
            command: Command::Scope(scope),
        });
        self.wait(Input::Call {
            call: NOBODY,
            command: Command::Pull {
                local_progress: false,
            },
        });
    }

    fn wait(&mut self, input: Input) {
        self.arrived += 1;
        self.waiting.push_back((self.arrived, input));
    }

    /// Feeds the driver what is waiting in arrival order, then fires its clocks come due. A frame
    /// the driver has granted no credit for waits, and what arrived after it goes first.
    pub(crate) fn run(&mut self, now: Time, outbox: &mut Outbox, watches: &mut Watches) {
        loop {
            let frame_first = match (self.frames.front(), self.waiting.front()) {
                (Some((at, socket, _)), waiting) => {
                    (!self.driver.holds(*socket) || self.driver.credit(*socket))
                        && waiting.is_none_or(|(next, _)| at < next)
                }
                (None, _) => false,
            };
            if frame_first {
                let Some((_, socket, text)) = self.frames.pop_front() else {
                    break;
                };
                outbox.effect(&CoreEffect::Taken);
                self.input(now, Input::Frame { socket, text }, outbox, watches);
            } else if let Some((_, input)) = self.waiting.pop_front() {
                self.input(now, input, outbox, watches);
            } else {
                break;
            }
        }
        // What is left is a frame of the socket the driver holds, waiting for its credit.
        let held = self
            .frames
            .front()
            .is_some_and(|(_, socket, _)| self.driver.holds(*socket));
        self.driver.queued(now, held);
        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| self.driver.due(now))) {
            self.driver
                .panicked(RemoteExit::panic(payload.as_ref(), None));
        }
        for effect in self.driver.effects() {
            self.release(effect, outbox, watches);
        }
    }

    /// Feeds one input to the driver and releases what it answers. A driver that panics ends: its
    /// calls answer the panic, and nothing it held is used again.
    fn input(&mut self, now: Time, input: Input, outbox: &mut Outbox, watches: &mut Watches) {
        // An ended driver's earlier queued calls must settle before stop lets the core drop it.
        let input = match input {
            Input::Call {
                call,
                command: Command::Close,
            } if self.ended() => {
                self.state = State::Stopped;
                self.release(
                    Effect::Answer {
                        call,
                        answer: Ok(Answered::Done),
                    },
                    outbox,
                    watches,
                );
                return;
            }
            input => input,
        };
        if let Err(payload) = catch_unwind(AssertUnwindSafe(|| self.driver.input(now, input))) {
            self.driver
                .panicked(RemoteExit::panic(payload.as_ref(), None));
        }
        for effect in self.driver.effects() {
            self.release(effect, outbox, watches);
        }
    }

    fn release(&mut self, effect: Effect, outbox: &mut Outbox, watches: &mut Watches) {
        let effect = match effect {
            Effect::Connect {
                socket,
                url,
                header,
            } => CoreEffect::Connect {
                socket,
                url,
                convex_client_header: header,
            },
            Effect::Send { socket, frame } => CoreEffect::Send {
                socket,
                message: frame,
            },
            Effect::Receive { .. } => return,
            Effect::Close { socket } => CoreEffect::Close { socket },
            Effect::Auth {
                op,
                provider,
                force_refresh,
            } => CoreEffect::Auth {
                op,
                provider,
                force_refresh_token: force_refresh,
            },
            Effect::Upload { op, request } => CoreEffect::Upload {
                op,
                upload: Upload {
                    size: request.size,
                    content_type: request.content_type,
                    upload_url: request.upload_url,
                },
            },
            Effect::Download { op, url, chunk } => CoreEffect::Download { op, url, chunk },
            Effect::Notify { op, tick } => {
                watches.remote(&tick, outbox);
                CoreEffect::Notify {
                    op,
                    tick: tick.into(),
                }
            }
            Effect::Answer { call, answer } if call == NOBODY => {
                if let Ok(Answered::Tick(tick)) = &answer {
                    watches.remote(tick, outbox);
                }
                return;
            }
            Effect::Answer { call, answer } => {
                let Ok(call) = u32::try_from(call) else {
                    return self.unaddressable(outbox, watches);
                };
                match &answer {
                    Ok(Answered::Tick(tick)) => watches.remote(tick, outbox),
                    Ok(Answered::Identity(accepted)) => self.accepted.push(accepted.clone()),
                    Ok(Answered::Done) => {}
                    Err(_) => watches.unreachable(),
                }
                outbox.settle(call, answered(answer));
                return;
            }
            Effect::Ended(ended) => {
                self.state = if self.state == State::Stopping {
                    State::Stopped
                } else {
                    State::Ended
                };
                self.frames.clear();
                watches.unreachable();
                CoreEffect::Ended {
                    failure: ended.err().map(|exit| exited(&exit)),
                }
            }
        };
        outbox.effect(&effect);
    }

    /// An id the host's wire cannot carry ends the driver with a typed failure.
    #[cold]
    #[inline(never)]
    fn unaddressable(&mut self, outbox: &mut Outbox, watches: &mut Watches) {
        self.driver.panicked(RemoteExit {
            code: "EMBEDDED_INVARIANT",
            message: "an id exceeds the host wire's range".to_owned(),
        });
        for effect in self.driver.effects() {
            self.release(effect, outbox, watches);
        }
    }
}

/// A POST's completion as the driver takes it: the reply, or why the host has none.
pub(crate) fn uploaded(
    reply: Option<UploadReply>,
    failure: Option<String>,
) -> Result<remote::upload::RemoteUploadReply, String> {
    match (reply, failure) {
        (Some(reply), None) => Ok(remote::upload::RemoteUploadReply {
            status: reply.status,
            body: reply.body,
        }),
        (_, failure) => Err(failure.unwrap_or_default()),
    }
}

fn answered(answer: Result<Answered, remote::RemoteError>) -> CoreAnswer {
    match answer {
        Ok(Answered::Tick(tick)) => CoreAnswer::Tick { tick: tick.into() },
        Ok(Answered::Identity(accepted)) => CoreAnswer::Identity {
            identity: accepted.into(),
        },
        Ok(Answered::Done) => CoreAnswer::Done,
        Err(error) => CoreAnswer::Failed {
            message: Failure::from(error).0,
        },
    }
}

#[cold]
#[inline(never)]
fn exited(exit: &RemoteExit) -> String {
    format!(
        "[convex-embedded:{}] remote actor exited: {}",
        exit.code, exit.message
    )
}
