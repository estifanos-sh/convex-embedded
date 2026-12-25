//! docs/spec/runtime/kernel.yaml, Turn

use crate::client::Arrived;
use crate::reads::Reads;
use binding::{CoreCall, CoreEffect, CoreInput, Failure, Message, Mode, Reader, Reply};
use remote::Operations;
use storage::StorageError;
use value::Time;

use super::{ClientState, Core, Phase, partial, slot};

impl Core {
    /// docs/spec/runtime/kernel.yaml, Transferred
    #[must_use]
    pub fn call(&mut self, now: Time, request: &[u8]) -> Message {
        if matches!(self.phase, Phase::Fenced(_) | Phase::Closed(_)) {
            return Reply::failed(&Failure::from(self.refused())).into();
        }
        self.store.clock().write(now);
        match binding::route(request) {
            Some(Mode::Core) => {}
            Some(Mode::Read) => return self.read(request),
            _ => return binding::run(&self.store, request),
        }
        match CoreCall::decode(request) {
            Ok(CoreCall::TransferChunk { op, index }) => {
                let mut reply = Vec::new();
                match self.post(op, index, &mut reply, &mut Reply::head) {
                    Ok(true) => reply.into(),
                    Ok(false) => Reply::none().into(),
                    Err(error) => Reply::failed(&error.into()).into(),
                }
            }
            Ok(CoreCall::BookRead { key }) => self.book(key),
            Ok(CoreCall::TransferAppend { op, piece }) => {
                Reply::done(self.append(now, op, piece).map_err(Failure::from)).into()
            }
            Err(refusal) => Reply::refused(refusal).into(),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Transferred; docs/spec/sync/peers.yaml, Dialed
    pub(super) fn book(&mut self, key: &[u8]) -> Message {
        let found = match <&[u8; 32]>::try_from(key) {
            Ok(key) => self.stored(&mut |step| step.book().read(key)),
            Err(_) => Ok(Vec::new()),
        };
        match found {
            Ok(addresses) => {
                let packed = storage::Addresses::encode(&addresses);
                let mut reply = Reply::ok(packed.len() + 10);
                reply.bytes(&packed);
                reply.finish().into()
            }
            Err(error) => Reply::failed(&error.into()).into(),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Slotted; docs/spec/sync/keys.yaml, Slot
    pub(super) fn slotted(&mut self, input: CoreInput<'_>) {
        match input {
            CoreInput::Slotted {
                op,
                secret,
                failure,
                marker,
            } => {
                self.slot.slotted(
                    op,
                    (secret, failure, marker),
                    &mut self.sealing,
                    &mut self.outbox,
                );
                // docs/spec/sync/peers.yaml, Unseated
                if self.slot.refused(&self.store) {
                    self.peers.unseated(&self.store);
                }
            }
            CoreInput::Filled { op, failure } => {
                self.slot.filled(op, failure, &mut self.outbox);
            }
            CoreInput::Emptied { op, failure } => {
                match self
                    .slot
                    .emptied(op, failure, &mut self.sealing, &mut self.outbox)
                {
                    slot::Emptied::Left(left) => self.outbox.sealer.left(left),
                    slot::Emptied::Nothing => {}
                }
            }
            _ => {}
        }
        self.outbox.marker(self.slot.marker(&self.store));
        self.calls.landed();
    }

    /// docs/spec/runtime/kernel.yaml, Turn
    #[inline(never)]
    pub(super) fn input<'a>(
        &mut self,
        now: Time,
        input: CoreInput<'a>,
        frames: &mut Vec<Arrived<'a>>,
    ) {
        match input {
            CoreInput::Frame { socket, text } => self.frame(socket, text, frames),
            input @ (CoreInput::Found { .. } | CoreInput::Browsed | CoreInput::Endpoint { .. }) => {
                self.found(now, &input);
            }
            CoreInput::Observe { peers, keys, spans } => {
                self.reports.observe(peers, keys);
                if !peers {
                    self.peers.rooms.unobserved();
                }
                self.outbox.spans.observe(now, spans);
            }
            CoreInput::Relay { down } => self.peers.relay(down),
            CoreInput::Marked { op, failure } => {
                if self.outbox.marked(op, failure) {
                    self.store.unsynced();
                }
            }
            input @ (CoreInput::Dialed { .. }
            | CoreInput::Linked { .. }
            | CoreInput::Received { .. }
            | CoreInput::Writable { .. }
            | CoreInput::Channeled { .. }
            | CoreInput::Unlinked { .. }) => {
                if let Some(mut trace) = self.outbox.traced() {
                    trace.peer(&input);
                }
                self.peer(now, input);
            }
            input @ (CoreInput::Slotted { .. }
            | CoreInput::Filled { .. }
            | CoreInput::Emptied { .. }) => {
                self.slotted(input);
            }
            input => self.take(now, input),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    pub(super) fn peer(&mut self, now: Time, input: CoreInput<'_>) {
        let moved = self.peers.link(input, &mut self.outbox);
        self.rendered(now, moved);
    }

    /// docs/spec/runtime/kernel.yaml, Listened, Broken; docs/spec/sync/peers.yaml, Book
    pub(super) fn found(&mut self, now: Time, input: &CoreInput<'_>) {
        let writes = match input {
            CoreInput::Found { key, addresses } => {
                match (
                    <&[u8; 32]>::try_from(key.as_slice()),
                    storage::Addresses::decode(addresses),
                ) {
                    (Ok(key), Some(_)) if !self.peers.wants(key) => false,
                    (Ok(key), Some(mut addresses)) => {
                        addresses.sort_unstable();
                        addresses.dedup();
                        self.peers.found(key, addresses);
                        true
                    }
                    _ => {
                        self.outbox.effect(&CoreEffect::Trace {
                            span: "peers.found".to_owned(),
                            failure: partial().into(),
                        });
                        false
                    }
                }
            }
            CoreInput::Browsed => {
                self.peers.browsed();
                true
            }
            CoreInput::Endpoint {
                open,
                relay,
                failure,
            } => {
                let mut draw = [0; 8];
                draw.copy_from_slice(&self.entropy.read()[..8]);
                self.peers.endpoint(
                    *open,
                    relay.clone(),
                    failure.as_ref(),
                    (now, u64::from_le_bytes(draw)),
                    &mut self.outbox,
                );
                false
            }
            _ => false,
        };
        if writes {
            let peers = &mut self.peers;
            (self.broken).read(&self.store, &mut self.budgets.found, |step| {
                peers.book(step)
            });
        }
    }

    /// docs/spec/runtime/kernel.yaml, Transferred; docs/spec/runtime/calls.yaml, Reads
    pub(super) fn read(&mut self, request: &[u8]) -> Message {
        let answers = &mut self.answers;
        let mut reply = Message::default();
        let (handlers, tally, calls) = (self.handlers.as_ref(), &self.tally, &self.calls);
        match crate::broken::Broken::held(self.broken.own(
            &self.store,
            crate::broken::Asked::Somebody,
            &mut self.budgets.file,
            |step| {
                let reads = Reads {
                    handlers,
                    store: step,
                    tally,
                    calls,
                };
                reply = binding::answer_reads(&reads, answers, request);
                Ok(())
            },
        )) {
            Ok(()) => reply,
            Err(error) => Reply::failed(&error.unwrap_or(StorageError::Ended).into()).into(),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Transferred
    pub fn transfer(
        &mut self,
        now: Time,
        op: u32,
        index: u32,
        out: &mut Vec<u8>,
    ) -> Result<bool, StorageError> {
        self.store.clock().write(now);
        self.post(op, index, out, &mut |out, _| {
            out.clear();
            out.resize(storage::CHUNK_ROOM, 0);
        })
    }

    /// docs/spec/runtime/kernel.yaml, Transferred
    pub fn append(&mut self, now: Time, op: u32, piece: &[u8]) -> Result<(), StorageError> {
        self.store.clock().write(now);
        #[cfg(unix)]
        if self.pack_piece(op, piece) {
            return Ok(());
        }
        let stage = self.operations().stage(op).ok_or(StorageError::Ended)?;
        match crate::broken::Broken::held(self.own(
            crate::broken::Asked::Somebody,
            |budgets| &mut budgets.file,
            |step| step.stage().append(stage, piece),
        )) {
            Ok(()) => Ok(()),
            Err(error) => Err(error.unwrap_or(StorageError::Ended)),
        }
    }

    pub(super) fn post(
        &mut self,
        op: u32,
        index: u32,
        out: &mut Vec<u8>,
        head: &mut dyn FnMut(&mut Vec<u8>, usize),
    ) -> Result<bool, StorageError> {
        let Some(content) = self.operations().content(op) else {
            return Ok(false);
        };
        let mut read = Ok(false);
        if self.openings.contains_key(&op) {
            let length = self
                .openings
                .get(&op)
                .and_then(|opening| opening.length(index));
            let Some(length) = length else {
                return Ok(false);
            };
            let mut opening = self.openings.remove(&op);
            let took = crate::broken::Broken::held(self.own(
                crate::broken::Asked::Somebody,
                |budgets| &mut budgets.file,
                |step| {
                    head(out, length);
                    read = opening
                        .as_mut()
                        .map_or(Ok(false), |opening| opening.read(step, index, out));
                    Ok(())
                },
            ));
            // docs/spec/fields/sealed.yaml, Served
            if let Some(opening) = opening {
                self.openings.insert(op, opening);
            }
            took.map_err(|error| error.unwrap_or(StorageError::Ended))?;
            return read;
        }
        match crate::broken::Broken::held(self.own(
            crate::broken::Asked::Somebody,
            |budgets| &mut budgets.file,
            |step| {
                read = step.file().read_chunk(content, index, out, head);
                Ok(())
            },
        )) {
            Ok(()) => {}
            Err(error) => return Err(error.unwrap_or(StorageError::Ended)),
        }
        read
    }

    pub(super) fn operations(&self) -> &Operations {
        match &self.client {
            ClientState::Idle(operations) => operations,
            ClientState::Active(client) => client.operations(),
        }
    }

    pub(super) fn operations_mut(&mut self) -> &mut Operations {
        match &mut self.client {
            ClientState::Idle(operations) => operations,
            ClientState::Active(client) => client.operations_mut(),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Turn
    pub fn exchange(&mut self, now: Time, inputs: &[u8]) -> Vec<u8> {
        self.slot.sealed = false;
        let mut reader = Reader::new(inputs);
        let mut decoded = Vec::new();
        while !reader.rest().is_empty() {
            match CoreInput::decode(&mut reader) {
                Ok(input) => decoded.push(input),
                Err(refusal) => {
                    return Reply::failed(&refused(&refusal, decoded.len(), inputs.len()));
                }
            }
        }
        let reply = self.run(now, decoded);
        // docs/spec/queries/watches.yaml, Taken
        self.took();
        reply
    }
}

/// docs/spec/runtime/kernel.yaml, Turn
#[cold]
#[optimize(size)]
#[inline(never)]
fn refused(refusal: &value::Refusal, taken: usize, length: usize) -> Failure {
    Failure::plain(format!(
        "{refusal} of a turn's {length} bytes of inputs, in its input {}",
        taken + 1
    ))
}
