//! The core's calls and the inputs a host hands it.

use crate::client::Arrived;
use crate::reads::Reads;
use binding::{CoreCall, CoreInput, Failure, Message, Mode, Reader, Reply};
use remote::Operations;
use storage::StorageError;
use value::Time;

use super::{ClientState, Core, Phase, partial, slot};

impl Core {
    /// The reply the store gives one call of the table, answered now. A transfer's call is the
    /// core's own: it reads and writes only through the operation it names while that operation
    /// is outstanding.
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

    /// Where the book last found the peer `key`, for a dial by key: none for a key it never
    /// found, or one that is not 32 bytes (docs/spec/sync/peers.yaml, Dialed).
    pub(super) fn book(&self, key: &[u8]) -> Message {
        let found = match <&[u8; 32]>::try_from(key) {
            Ok(key) => self.store.book().read(key),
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

    /// The host's slot answered a read or a write (docs/spec/sync/keys.yaml, Slot).
    pub(super) fn slotted(&mut self, input: CoreInput<'_>) {
        match input {
            CoreInput::Slotted {
                op,
                secret,
                failure,
            } => self
                .slot
                .slotted(op, secret, failure, &mut self.sealing, &mut self.outbox),
            CoreInput::Filled { op, failure } => self.slot.filled(op, failure, &mut self.outbox),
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
    }

    /// One input of a turn, before the turn's work: a socket's frame joins `frames`.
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
                self.found(&input);
            }
            CoreInput::Observe { peers, keys, spans } => {
                self.reports.observe(peers, keys);
                self.outbox.spans.observe(now, spans);
            }
            CoreInput::Relay { down } => self.peers.relay(down),
            CoreInput::Marked { op, failure } => self.outbox.marked(op, failure),
            input @ (CoreInput::Session { .. }
            | CoreInput::Dialed { .. }
            | CoreInput::Linked { .. }
            | CoreInput::Received { .. }
            | CoreInput::Writable { .. }
            | CoreInput::Channeled { .. }
            | CoreInput::Unlinked { .. }) => {
                if let Some(mut trace) = self.outbox.traced() {
                    trace.peer(&input);
                }
                self.peer(input);
            }
            input @ (CoreInput::Slotted { .. }
            | CoreInput::Filled { .. }
            | CoreInput::Emptied { .. }) => {
                self.slotted(input);
            }
            input => self.take(now, input),
        }
    }

    /// A session handle's open or close, or one of the endpoint's link events.
    pub(super) fn peer(&mut self, input: CoreInput<'_>) {
        if let CoreInput::Session { call, open } = input {
            self.peers.share(call, open);
        } else if let Err(error) = self.peers.link(&self.store, input, &mut self.outbox) {
            self.failure.get_or_insert_with(|| error.into());
        }
    }

    /// A DNS-SD resolve or browse the host reported, written to the book, or the wanted set
    /// (docs/spec/sync/peers.yaml, Book). A resolve of a key not wanted is ignored. A key that is
    /// not 32 bytes, or addresses that end inside one, is not the host's to send: it fails the
    /// store as any input that does not decode.
    pub(super) fn found(&mut self, input: &CoreInput<'_>) {
        let written = match input {
            CoreInput::Found { key, addresses } => {
                match (
                    <&[u8; 32]>::try_from(key.as_slice()),
                    storage::Addresses::decode(addresses),
                ) {
                    (Ok(key), Some(_)) if !self.peers.wants(key) => Ok(()),
                    (Ok(key), Some(mut addresses)) => {
                        addresses.sort_unstable();
                        addresses.dedup();
                        self.peers.found(key);
                        self.store.book().found(key, &addresses).map(|_| ())
                    }
                    _ => Err(partial()),
                }
            }
            CoreInput::Browsed => self.store.book().browsed(),
            CoreInput::Endpoint { open, relay } => {
                self.peers.endpoint(*open, relay.clone());
                Ok(())
            }
            _ => Ok(()),
        };
        if let Err(error) = written {
            self.failure.get_or_insert_with(|| error.into());
        }
    }

    /// The reads a call encodes, answered in order as one store job.
    pub(super) fn read(&mut self, request: &[u8]) -> Message {
        let reads = Reads {
            handlers: self.handlers.as_ref(),
            store: &self.store,
            tally: &self.tally,
            calls: &self.calls,
        };
        let answers = &mut self.answers;
        let mut reply = Message::default();
        match self
            .store
            .job(&mut |_| reply = binding::answer_reads(&reads, answers, request))
        {
            Ok(()) => reply,
            Err(error) => Reply::failed(&error.into()).into(),
        }
    }

    /// Reads chunk `index` of what the unanswered POST `op` sends into the host's reusable
    /// buffer, after `storage::CHUNK_ROOM` bytes of nonce space. A chunk past the end, or of a
    /// POST no longer outstanding, answers `false`.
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

    /// Appends `piece` to the stage the unanswered read `op` fills; a read no longer
    /// outstanding has no stage, and its bytes are refused as an ended stage's are.
    pub fn append(&mut self, now: Time, op: u32, piece: &[u8]) -> Result<(), StorageError> {
        self.store.clock().write(now);
        #[cfg(unix)]
        if self.pack_piece(op, piece) {
            return Ok(());
        }
        let stage = self.operations().stage(op).ok_or(StorageError::Ended)?;
        let mut appended = Ok(());
        self.store
            .job(&mut |store| appended = store.stage().append(stage, piece))?;
        appended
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
        if let Some(opening) = self.openings.get_mut(&op) {
            // docs/spec/fields/sealed.yaml, Served
            let Some(length) = opening.length(index) else {
                return Ok(false);
            };
            self.store.job(&mut |store| {
                head(out, length);
                read = opening.read(store, index, out);
            })?;
            return read;
        }
        self.store
            .job(&mut |store| read = store.file().read_chunk(content, index, out, head))?;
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

    /// Takes the host's `inputs` (each a `CoreInput`, encoded in turn) in order, does at most one
    /// bounded unit of maintenance, and answers the reply holding the step and then the effects
    /// the outbox released. Inputs that refuse to decode take none of them.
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
        self.run(now, decoded)
    }
}

/// A turn's inputs that refused to decode, whole: what the codec expected where, which input it
/// read, and the turn's length, so a truncated turn reads as one.
#[cold]
#[optimize(size)]
#[inline(never)]
fn refused(refusal: &value::Refusal, taken: usize, length: usize) -> Failure {
    Failure::plain(format!(
        "{refusal} of a turn's {length} bytes of inputs, in its input {}",
        taken + 1
    ))
}
