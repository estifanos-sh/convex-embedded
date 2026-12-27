//! docs/spec/runtime/kernel.yaml, Turn, Driven, Transferred

use binding::{CoreAnswer, CoreCall, CoreEffect, CoreInput, Failure, Message, Mode, Reader, Reply};
use storage::StorageError;
use value::Time;

use crate::asks::Stored;
use crate::broken::{Asked, Broken};
use crate::calls::CallId;
use crate::journal::Asker;
use crate::life::Life;
use crate::open::Open;
use crate::outbox::On;
use crate::reads::Reads;
use crate::slot;
use crate::tabs::Receipt;
use crate::turn::{Effects, Turn};
use crate::{Core, done, partial, signed};

impl Core {
    /// docs/spec/runtime/kernel.yaml, Turn
    pub fn input<'a>(&mut self, input: CoreInput<'a>, now: Time, out: &mut Effects<'a>) {
        self.lend(now, |open, turn| open.input(turn, input, &mut out.frames));
    }

    /// docs/spec/runtime/kernel.yaml, Transferred
    #[must_use]
    pub fn call(&mut self, now: Time, request: &[u8]) -> Message {
        if matches!(self.life, Life::Fenced { .. } | Life::Closed { .. }) {
            return Reply::failed(&Failure::from(self.life.refused())).into();
        }
        self.open.store.clock().write(now);
        match binding::route(request) {
            Some(Mode::Core) => {}
            Some(Mode::Read) => return self.lend(now, |open, turn| open.read(turn, request)),
            _ => return binding::run(&self.open.store, request),
        }
        match CoreCall::decode(request) {
            Ok(CoreCall::TransferChunk { op, index }) => {
                let mut reply = Vec::new();
                let posted = self.lend(now, |open, turn| {
                    open.post(turn, op, index, &mut reply, &mut Reply::head)
                });
                match posted {
                    Ok(true) => reply.into(),
                    Ok(false) => Reply::none().into(),
                    Err(error) => Reply::failed(&error.into()).into(),
                }
            }
            Ok(CoreCall::BookRead { key }) => self.lend(now, |_, turn| turn.book(key)),
            Ok(CoreCall::TransferAppend { op, piece }) => {
                Reply::done(self.append(now, op, piece).map_err(Failure::from)).into()
            }
            Err(refusal) => Reply::refused(refusal).into(),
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
        self.open.store.clock().write(now);
        self.lend(now, |open, turn| {
            open.post(turn, op, index, out, &mut |out, _| {
                out.clear();
                out.resize(storage::CHUNK_ROOM, 0);
            })
        })
    }

    /// docs/spec/runtime/kernel.yaml, Transferred
    pub fn append(&mut self, now: Time, op: u32, piece: &[u8]) -> Result<(), StorageError> {
        self.open.store.clock().write(now);
        self.lend(now, |open, turn| {
            #[cfg(unix)]
            if open.pack_piece(op, piece) {
                return Ok(());
            }
            let stage = open
                .client
                .operations()
                .stage(op)
                .ok_or(StorageError::Ended)?;
            match Broken::held(turn.own(
                Asked::Somebody,
                |slots| &mut slots.file,
                |step| step.stage().append(stage, piece),
            )) {
                Ok(()) => Ok(()),
                Err(error) => Err(error.unwrap_or(StorageError::Ended)),
            }
        })
    }

    /// docs/spec/runtime/kernel.yaml, Turn; docs/spec/queries/watches.yaml, Taken
    pub fn exchange(&mut self, now: Time, inputs: &[u8]) -> Vec<u8> {
        self.open.slot.sealed = false;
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

    /// docs/spec/queries/watches.yaml, Taken; docs/spec/runtime/calls.yaml, Took
    pub fn took(&mut self) -> u32 {
        let settled = self.host.out.settled();
        self.open.calls.took(&settled)
    }
}

impl Open {
    /// docs/spec/runtime/kernel.yaml, Turn
    #[inline(never)]
    #[expect(clippy::too_many_lines, reason = "docs/spec/runtime/kernel.yaml, Turn")]
    fn input<'a>(
        &mut self,
        turn: &mut Turn<'_>,
        input: CoreInput<'a>,
        frames: &mut Vec<crate::client::Arrived<'a>>,
    ) {
        // docs/spec/runtime/kernel.yaml, Journaled
        self.journal.note(&input);
        let closed = matches!(turn.life, Life::Closed { .. });
        match input {
            CoreInput::Frame { socket, text } => self.frame(turn, socket, text, frames),
            input @ (CoreInput::Found { .. } | CoreInput::Browsed | CoreInput::Endpoint { .. }) => {
                self.found(turn, &input);
            }
            CoreInput::Observe { peers, keys, spans } => {
                self.reports.observe(peers, keys);
                if !peers {
                    self.peers.rooms.unobserved();
                }
                turn.out.spans.observe(turn.now, spans);
            }
            CoreInput::Relay { down } => self.peers.relay(down),
            CoreInput::Marked { op, failure } => {
                if turn.out.marked(op, failure) {
                    turn.store.unsynced();
                }
            }
            input @ (CoreInput::Dialed { .. }
            | CoreInput::Linked { .. }
            | CoreInput::Received { .. }
            | CoreInput::Writable { .. }
            | CoreInput::Channeled { .. }
            | CoreInput::Unlinked { .. }) => {
                if let Some(mut trace) = turn.out.traced() {
                    trace.peer(&input);
                }
                self.peer(turn, input);
            }
            input @ (CoreInput::Slotted { .. }
            | CoreInput::Filled { .. }
            | CoreInput::Emptied { .. }) => self.slotted(turn, input),
            CoreInput::Start { call, options } => self.start(turn, Asker::Host(call), options),
            CoreInput::Stop { call } => self.stop(turn, call),
            CoreInput::Flush { call }
            | CoreInput::Reset { call }
            | CoreInput::Fence { call, .. }
                if closed =>
            {
                self.refuse(turn, CallId::Made(call));
            }
            CoreInput::Close { call } if closed => {
                let answer = turn.store.close_step().map(|_| ()).map_err(Failure::from);
                self.settle(turn, CallId::Made(call), done(answer));
            }
            CoreInput::Arrive { call, hosted } => self.arrive(turn, call, hosted),
            input @ CoreInput::Attach { .. } => self.attach(turn, input),
            CoreInput::Ack {
                client,
                mutation_ids,
            } => self.receipts(
                turn,
                Receipt::Ack {
                    client,
                    mutations: mutation_ids,
                },
            ),
            CoreInput::Keep {
                client,
                mutation_ids,
            } => self.receipts(
                turn,
                Receipt::Keep {
                    client,
                    mutations: mutation_ids,
                },
            ),
            CoreInput::Gone { worker } => {
                if let Some(provider) = self.tabs.scope.gone(&worker) {
                    self.depart(turn, provider);
                    self.leave(turn, provider);
                }
            }
            CoreInput::Ended { client } => {
                turn.out.acks.ended(&client);
                if self.tabs.scope.ended(&client) {
                    self.receipts(turn, Receipt::Clear { client });
                }
            }
            CoreInput::Applied { provider, landed } => {
                turn.out
                    .acks
                    .applied(provider, u64::try_from(landed).unwrap_or(0));
            }
            CoreInput::Heard { fence, leader } => {
                if let Some(failure) = self.tabs.scope.heard(&fence, &leader) {
                    turn.out.effect(&CoreEffect::Deposed { failure });
                }
            }
            CoreInput::Auth {
                call,
                provider,
                source,
                fresh,
            } => {
                self.set_source(turn, provider, source, fresh, None);
                self.settle(turn, CallId::Made(call), CoreAnswer::Done);
            }
            CoreInput::Retire { provider } => self.leave(turn, provider),
            CoreInput::Visibility { provider, visible } => {
                self.show(provider, visible);
                if !visible {
                    turn.hidden();
                }
            }
            CoreInput::Pressed => self.pressed(),
            input @ CoreInput::Token { .. } => self.token(turn, input),
            CoreInput::Call { call, request } => self.called(turn, call, request),
            input @ CoreInput::Abandon { .. } => self.order(turn, input),
            input @ CoreInput::Install { .. } => self.install_input(turn, input),
            #[cfg(unix)]
            CoreInput::Downloaded {
                op,
                status,
                failure,
            } if self.install.served_mut().and_then(|served| served.op()) == Some(op) => {
                self.pack_fetched(turn, op, status, failure.as_ref());
            }
            input @ CoreInput::Jobs { .. } => self.scheduled_jobs(turn, &input),
            CoreInput::Fetched { op, reply, failure } => self.fetched(turn, op, reply, failure),
            input @ (CoreInput::Stage { .. }
            | CoreInput::Write { .. }
            | CoreInput::Open { .. }
            | CoreInput::Release { .. }) => self.files(turn, input),
            input @ (CoreInput::Watch { .. } | CoreInput::Unwatch { .. }) => {
                self.watch(turn, input);
            }
            CoreInput::Unheld { watch } => turn.out.joined(watch),
            CoreInput::Shown { watch, owed } => {
                turn.out.fan.told(watch, Some(owed));
                turn.out.leases();
            }
            CoreInput::Commit { call, change } => {
                self.replication.owe();
                let at = self.watches.moved(&change);
                turn.out.settle_at(
                    (turn.store, &mut turn.budget.broken, &mut self.sealer),
                    CallId::Made(call),
                    CoreAnswer::Committed { at: signed(at) },
                    at,
                    On::Device(None),
                );
            }
            CoreInput::Flush { call } => self.asks.flushes.push(call),
            CoreInput::Fence {
                call,
                floor,
                leader,
            } => self.asks.stored.push_back(Stored::Fence {
                call,
                floor,
                leader,
            }),
            CoreInput::Reset { call } => self.asks.stored.push_back(Stored::Reset { call }),
            CoreInput::Close { call } => {
                self.closes(turn);
                self.asks.closes.push(call);
            }
            input @ (CoreInput::Connected { .. }
            | CoreInput::Closed { .. }
            | CoreInput::Network { .. }
            | CoreInput::Uploaded { .. }
            | CoreInput::Downloaded { .. }) => self.give(input),
        }
    }

    /// docs/spec/runtime/kernel.yaml, Leased, Journaled
    pub(crate) fn scheduled_jobs(&mut self, turn: &mut Turn<'_>, input: &CoreInput<'_>) {
        self.schedule.take(input);
        let (_, _, link) = self.ladder(turn.life);
        self.relink(link);
    }

    /// docs/spec/runtime/kernel.yaml, Journaled
    pub(crate) fn replayed_jobs(&mut self, turn: &mut Turn<'_>, local: bool) {
        let input = CoreInput::Jobs { local };
        self.journal.note(&input);
        self.scheduled_jobs(turn, &input);
    }

    /// docs/spec/runtime/kernel.yaml, Slotted; docs/spec/sync/keys.yaml, Slot
    pub(crate) fn slotted(&mut self, turn: &mut Turn<'_>, input: CoreInput<'_>) {
        match input {
            CoreInput::Slotted {
                op,
                secret,
                failure,
                marker,
            } => self
                .slot
                .slotted(op, (secret, failure, marker), &mut self.sealing, turn.out),
            CoreInput::Filled { op, failure } => self.slot.filled(op, failure, turn.out),
            CoreInput::Emptied { op, failure } => {
                match self.slot.emptied(op, failure, &mut self.sealing, turn.out) {
                    slot::Emptied::Left(left) => self.sealer.left(left),
                    slot::Emptied::Nothing => {}
                }
            }
            _ => {}
        }
        // docs/spec/sync/peers.yaml, Unseated
        if self.slot.unseats(turn.store) {
            self.peers.unseated(turn.store);
        }
        turn.out.marker(self.slot.marker(turn.store));
        self.calls.landed();
    }

    /// docs/spec/runtime/kernel.yaml, Listened
    pub(crate) fn peer(&mut self, turn: &mut Turn<'_>, input: CoreInput<'_>) {
        let moved = self.peers.link(input, turn.out);
        self.rendered(turn, moved);
    }

    /// docs/spec/runtime/kernel.yaml, Listened, Broken; docs/spec/sync/peers.yaml, Book
    pub(crate) fn found(&mut self, turn: &mut Turn<'_>, input: &CoreInput<'_>) {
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
                        turn.out.effect(&CoreEffect::Trace {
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
                draw.copy_from_slice(&turn.entropy.read()[..8]);
                self.peers.endpoint(
                    *open,
                    relay.clone(),
                    failure.as_ref(),
                    (turn.now, u64::from_le_bytes(draw)),
                    turn.out,
                );
                false
            }
            _ => false,
        };
        if writes {
            let peers = &mut self.peers;
            turn.budget
                .broken
                .read(turn.store, &mut turn.budget.slots.found, |step| {
                    peers.book(step)
                });
        }
    }

    /// docs/spec/runtime/kernel.yaml, Transferred; docs/spec/runtime/calls.yaml, Reads
    pub(crate) fn read(&mut self, turn: &mut Turn<'_>, request: &[u8]) -> Message {
        let answers = &mut self.files.answers;
        let mut reply = Message::default();
        let (handlers, tally, calls) = (self.handlers.as_ref(), &self.tally, &self.calls);
        match Broken::held(turn.own(
            Asked::Somebody,
            |slots| &mut slots.file,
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

    /// docs/spec/fields/sealed.yaml, Served
    pub(crate) fn post(
        &mut self,
        turn: &mut Turn<'_>,
        op: u32,
        index: u32,
        out: &mut Vec<u8>,
        head: &mut dyn FnMut(&mut Vec<u8>, usize),
    ) -> Result<bool, StorageError> {
        let Some(content) = self.client.operations().content(op) else {
            return Ok(false);
        };
        let mut read = Ok(false);
        if self.files.openings.contains_key(&op) {
            let length = self
                .files
                .openings
                .get(&op)
                .and_then(|opening| opening.length(index));
            let Some(length) = length else {
                return Ok(false);
            };
            let mut opening = self.files.openings.remove(&op);
            let took = Broken::held(turn.own(
                Asked::Somebody,
                |slots| &mut slots.file,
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
                self.files.openings.insert(op, opening);
            }
            took.map_err(|error| error.unwrap_or(StorageError::Ended))?;
            return read;
        }
        match Broken::held(turn.own(
            Asked::Somebody,
            |slots| &mut slots.file,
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
}

impl Turn<'_> {
    /// docs/spec/runtime/kernel.yaml, Transferred; docs/spec/sync/peers.yaml, Dialed
    pub(crate) fn book(&mut self, key: &[u8]) -> Message {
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
