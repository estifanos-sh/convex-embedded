//! The device's core: the store and its replication client, owned by the one thread its host gives
//! it and advanced only by that host's calls (sans-IO §2.1). A call of the table answers at once
//! ([`Core::call`]); everything else crosses as one exchange a turn ([`Core::exchange`]): the
//! host's queued inputs in, the effects the core released out, and whether more is owed, which the
//! host continues on an event of its own, never a clock.

// A failure crosses the binding as the crate's typed error; a panic crosses as nothing.
#![deny(clippy::unwrap_used, clippy::expect_used)]

mod client;
mod direct;
mod outbox;

use std::sync::Arc;
use std::{cell::Cell, marker::PhantomData};

use binding::{CoreAnswer, CoreInput, Failure, Message, Reader, Reply};
use storage::{EmbeddedStore, StorageError};
use value::Entropy;

pub use value::Time;

use crate::client::Client;
use crate::outbox::Outbox;

/// Whether the core owes more work: the host continues a `Busy` core on an event it posts itself.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Step {
    Busy,
    Idle,
}

pub struct Core {
    issued: u32,
    stale: usize,
    owner: PhantomData<Cell<()>>,
    entropy: Entropy,
    store: Arc<EmbeddedStore>,
    client: Option<Client>,
    outbox: Outbox,
}

impl Core {
    /// Opens the store at `path` on the calling thread, the one that will own the core.
    pub fn open(
        path: &str,
        selector_key: &str,
        default_identity_key: &str,
        entropy: [u8; 32],
        now: Time,
    ) -> Result<Self, StorageError> {
        let mut entropy = Entropy::new(entropy);
        Ok(Self {
            issued: 0,
            stale: 0,
            owner: PhantomData,
            store: Arc::new(EmbeddedStore::open(
                path,
                selector_key,
                default_identity_key,
                entropy.read(),
                now,
            )?),
            entropy,
            client: None,
            outbox: Outbox::default(),
        })
    }

    /// The reply the store gives one call of the table, answered now.
    #[must_use]
    pub fn call(&mut self, now: Time, request: &[u8]) -> Message {
        self.store.clock().write(now);
        binding::run(&self.store, request)
    }

    /// Reads a content chunk on the owning thread into the host's reusable buffer, after
    /// `storage::CHUNK_ROOM` bytes of checksum space. An absent chunk answers `false`.
    pub fn chunk(
        &mut self,
        now: Time,
        content: u64,
        index: u32,
        out: &mut Vec<u8>,
    ) -> Result<bool, StorageError> {
        self.store.clock().write(now);
        let mut read = Ok(false);
        self.store.job(&mut |store| {
            read = store.file().read_chunk(content, index, out, &mut |out, _| {
                out.clear();
                out.resize(storage::CHUNK_ROOM, 0);
            });
        })?;
        read
    }

    /// Takes the host's `inputs` (each a `CoreInput`, encoded in turn) in order, does at most one
    /// bounded unit of maintenance, and answers the reply holding the step and then the effects
    /// the outbox released. Inputs that refuse to decode take none of them.
    pub fn exchange(&mut self, now: Time, inputs: &[u8]) -> Vec<u8> {
        let mut reader = Reader::new(inputs);
        let mut decoded = Vec::new();
        while !reader.rest().is_empty() {
            match CoreInput::decode(&mut reader) {
                Ok(input) => decoded.push(input),
                Err(refusal) => return Reply::refused(refusal),
            }
        }
        self.store.clock().write(now);
        for input in decoded {
            self.take(now, input);
        }
        // A run holds the gate from its start to its finish: nothing the client does lands
        // between its reads, and the call that finishes it is the host's cue to exchange again.
        let step = if self.store.gate().held() {
            Step::Idle
        } else {
            if let Some(client) = &mut self.client {
                client.run(now, &mut self.outbox);
                self.issued = client.issued();
                self.stale = client.stale();
                if client.closed() {
                    self.client = None;
                }
            }
            match self.maintain() {
                Ok(step) => step,
                Err(error) => return Reply::failed(error.into()),
            }
        };
        let effects = self.outbox.release();
        let mut out = Reply::ok(1 + effects.len());
        out.bool(step == Step::Busy);
        out.raw(&effects);
        out.finish()
    }

    pub fn reading(&self) -> bool {
        self.client.as_ref().is_some_and(|client| !client.ended())
    }

    /// Closes the store; a client still running ends with it, its effects never performed.
    pub fn close(&mut self, now: Time) -> Result<(), StorageError> {
        self.store.clock().write(now);
        self.client = None;
        self.store.close()
    }

    fn take(&mut self, now: Time, input: CoreInput) {
        match input {
            CoreInput::Start { call, options } => {
                let answer = if self.client.is_some() {
                    Err(Failure("remote client is already started".to_owned()))
                } else {
                    Client::open(
                        options,
                        Arc::clone(&self.store),
                        Entropy::new(self.entropy.read()),
                        now,
                        self.issued,
                        self.stale,
                    )
                    .map(|client| self.client = Some(client))
                };
                self.outbox.settle(call, done(answer));
            }
            CoreInput::Stop { call } => match &mut self.client {
                Some(client) => client.stop(call),
                None => {
                    self.outbox.settle(call, CoreAnswer::Done);
                }
            },
            CoreInput::Pull { call, .. }
            | CoreInput::Identity { call }
            | CoreInput::Scope { call, .. }
                if self.client.is_none() =>
            {
                self.outbox.settle(call, absent());
            }
            CoreInput::Connected { .. }
            | CoreInput::Closed { .. }
            | CoreInput::Frame { .. }
            | CoreInput::Token { .. }
            | CoreInput::Uploaded { .. }
            | CoreInput::Downloaded { .. }
            | CoreInput::Notified { .. }
                if self.client.is_none() =>
            {
                self.stale = self.stale.saturating_add(1);
            }
            input => {
                if let Some(client) = &mut self.client {
                    client.give(input);
                }
            }
        }
    }

    /// One bounded unit of the store's maintenance: the step its commits owe, else the step an
    /// idle wake asks for. `Busy` when one ran, so the host comes back for the next.
    fn maintain(&self) -> Result<Step, StorageError> {
        let mut stepped = Ok(false);
        self.store.job(&mut |store| {
            let maintenance = store.maintenance();
            let due = maintenance.due();
            stepped = if due > 0 {
                maintenance.step(due).map(|_| true)
            } else {
                maintenance.idle()
            };
        })?;
        Ok(if stepped? { Step::Busy } else { Step::Idle })
    }
}

fn done(answer: Result<(), Failure>) -> CoreAnswer {
    match answer {
        Ok(()) => CoreAnswer::Done,
        Err(failure) => failed(&failure),
    }
}

#[cold]
#[inline(never)]
fn failed(Failure(message): &Failure) -> CoreAnswer {
    CoreAnswer::Failed {
        message: message.clone(),
    }
}

#[cold]
#[inline(never)]
fn absent() -> CoreAnswer {
    failed(&Failure("remote client is not started".to_owned()))
}
