//! docs/spec/sync/link.yaml, Framed

use storage::room::Order;

use super::reading::{Draft, Effect};
use super::types::{Message, Named};
use super::wired::{Wired, body};
use super::{BOUND, Delta, Greeted, Inbound, Moved, Next, Out, Owed, StorageError, Stream};

/// docs/spec/storage/lifecycle.yaml, Owed; docs/spec/sync/link.yaml, Framed
#[derive(Default)]
pub struct Packet {
    buffer: Inbound,
}

impl Packet {
    pub(super) fn consume(&mut self, at: usize, copied: &mut u64) {
        self.buffer.consume(at, copied);
    }
}

/// docs/spec/runtime/dispatch.yaml, Harness; docs/spec/sync/link.yaml, Framed
#[cfg(feature = "counters")]
#[must_use]
pub fn told(bytes: &[u8]) -> (Vec<Vec<Named>>, bool) {
    let mut buffer = Inbound::default();
    buffer.extend(bytes);
    let mut frames = Vec::new();
    let mut at = 0;
    while let (Next::Whole(body), end) = buffer.peek(at, BOUND) {
        at = end;
        match Wired::decode(body, "") {
            Ok(Wired::Frame { writes, .. }) => frames.extend(writes),
            Ok(Wired::Message(_)) => {}
            Err(_) => return (frames, false),
        }
    }
    (frames, at == bytes.len())
}

impl Stream {
    /// docs/spec/sync/link.yaml, Framed
    #[must_use]
    pub fn encode(&mut self, message: &Message) -> Vec<u8> {
        let bytes = match message {
            Message::Frame {
                header,
                signature,
                writes,
            } => Wired::Frame {
                header: header.clone(),
                signature: *signature,
                writes: writes.clone(),
            }
            .encode(),
            other => Wired::Message(other.clone()).encode(),
        };
        if matches!(message, Message::Keys { .. }) {
            self.counts.key_bytes += bytes.len() as u64;
        }
        self.counts.bytes_out += bytes.len() as u64;
        bytes
    }

    /// docs/spec/sync/peers.yaml, Signed, Bounded, Checked
    pub fn bytes(&mut self, link: u32, bytes: &[u8]) -> Result<Moved, StorageError> {
        self.append(link, bytes);
        let Some(owed) = self.incoming(link) else {
            return Ok(Moved::default());
        };
        match self.read_incoming(link, owed.input(), None) {
            Ok((moved, landing)) => {
                self.returned_incoming(link, Owed::Fresh(owed.into_input()));
                self.publish(landing);
                Ok(moved)
            }
            Err(error) => {
                let again = owed.unread(error.clone())?;
                self.returned_incoming(link, again);
                Err(error)
            }
        }
    }

    pub fn append(&mut self, link: u32, bytes: &[u8]) {
        self.counts.bytes_in += bytes.len() as u64;
        if let Some(far) = self.links.get_mut(&link) {
            let (Owed::Fresh(input) | Owed::Again { input, .. }) = &mut far.inbound;
            input.buffer.extend(bytes);
        }
    }

    pub fn pending(&self) -> impl Iterator<Item = u32> + '_ {
        self.links
            .iter()
            .filter(|(_, far)| {
                let buffer = &far.inbound.input().buffer;
                matches!(far.greeted, Greeted::Unopened)
                    || !matches!(buffer.peek(buffer.position(), BOUND).0, Next::Partial)
            })
            .map(|(link, _)| *link)
    }

    pub fn incoming(&mut self, link: u32) -> Option<Owed<Packet>> {
        let far = self.links.get_mut(&link)?;
        Some(std::mem::replace(
            &mut far.inbound,
            Owed::Fresh(Packet::default()),
        ))
    }

    pub fn returned_incoming(&mut self, link: u32, owed: Owed<Packet>) {
        if let Some(far) = self.links.get_mut(&link) {
            far.inbound = owed;
        }
    }

    /// docs/spec/sync/peers.yaml, Verdict
    pub fn read_incoming(
        &self,
        link: u32,
        input: &Packet,
        covers: Option<&dyn storage::room::Covers>,
    ) -> Result<(Moved, Delta), StorageError> {
        let Some(far) = self.links.get(&link) else {
            return Ok((Moved::default(), self.reading().finish()));
        };
        let mut messages = Vec::new();
        let mut fault = false;
        let mut undecoded = false;
        let mut at = input.buffer.position();
        loop {
            let (next, end) = input.buffer.peek(at, BOUND);
            at = end;
            match next {
                Next::Whole(body) => {
                    // docs/spec/sync/peers.yaml, Bounded; docs/spec/errors/codes.yaml, PeerRefused
                    let Ok(wired) = Wired::decode(body, &self.name) else {
                        undecoded = true;
                        break;
                    };
                    messages.push(wired);
                }
                Next::Partial => break,
                Next::Past | Next::Garbled => {
                    fault = true;
                    break;
                }
            }
        }
        let mut reading = self.reading();
        reading.covers = covers;
        let store = self.store();
        let moved = store.rooms().event(|event| {
            Ok(reading
                .lend_in(event, |stream, order| {
                    if matches!(far.greeted, Greeted::Unopened) {
                        stream.linking(order, link);
                    }
                    if stream.wired(order, link, messages, fault) {
                        stream.part(link);
                    } else if undecoded {
                        stream.undecoded(link);
                    }
                    stream.out.edit(Effect::Consumed(link, at));
                })?
                .1)
        });
        match moved {
            Ok(moved) => Ok((moved, reading.finish())),
            // docs/spec/storage/end.md, Failed; docs/spec/errors/codes.yaml, PeerRefused
            Err(StorageError::Decode { .. }) => {
                let mut refused = self.reading();
                refused.undecoded(link);
                Ok((Moved::default(), refused.finish()))
            }
            Err(error) => Err(error),
        }
    }
}

impl Draft<'_> {
    /// docs/spec/sync/peers.yaml, Signed, Bounded
    pub(super) fn part(&mut self, link: u32) {
        if self.connected(link) {
            self.out.push(Out::Fault { link });
            self.unlinked(link);
        }
    }

    /// docs/spec/storage/end.md, Failed
    fn undecoded(&mut self, link: u32) {
        if self.connected(link) {
            self.out.push(Out::Undecoded { link });
            self.unlinked(link);
        }
    }

    /// docs/spec/sync/peers.yaml, Bounded, Signed, Checked
    fn wired(
        &mut self,
        order: &mut Order<'_, '_>,
        link: u32,
        messages: Vec<Wired>,
        mut fault: bool,
    ) -> bool {
        for wired in messages {
            match wired {
                Wired::Message(message) => {
                    if self.connected(link) {
                        self.message(order, link, message);
                        self.proving(order);
                    }
                }
                Wired::Frame {
                    header,
                    signature,
                    writes,
                } => {
                    if order.room.gone(header.author) {
                        self.counts.dropped += 1;
                        continue;
                    }
                    let bodied = writes
                        .as_ref()
                        .is_none_or(|writes| body(&self.name, writes) == header.body);
                    if !bodied || !self.signed(&header, &signature) {
                        self.counts.forged += 1;
                        fault = true;
                        break;
                    }
                    if writes.as_deref().is_some_and(|writes| !self.fits(writes)) {
                        self.counts.refused += 1;
                        fault = true;
                        break;
                    }
                    if !self.connected(link) {
                        continue;
                    }
                    match writes {
                        Some(named) => self.named(order, link, header, signature, &named),
                        None => self.headed(order, &header, signature),
                    }
                    self.proving(order);
                }
            }
        }
        fault
    }

    /// docs/spec/sync/peers.yaml, Checked, Projected
    fn fits(&self, writes: &[Named]) -> bool {
        writes.iter().all(|write| {
            self.tables.get(&write.table).is_some_and(|merged| {
                merged.contains(&write.field) == write.own
                        // docs/spec/fields/sealed.yaml, Unindexed
                        || (!write.own && matches!(write.value, None | Some(::value::Value::Bytes(_))))
            })
        })
    }
}
