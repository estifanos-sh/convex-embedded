//! docs/spec/sync/link.yaml, Framed; docs/spec/sync/peers.yaml, Bounded, Signed, Checked

use storage::room::Order;
use storage::{Owed, StorageError};
use value::Value;

use super::draft::{Delta, Draft};
use super::message::{Message, body};
use super::peer::{Greeted, Peer};
use super::{Moved, Named, Out, Stream};
use crate::link::BOUND;
use crate::link::inbound::{Inbound, Next};

/// docs/spec/storage/lifecycle.yaml, Owed; docs/spec/sync/link.yaml, Framed
#[derive(Default)]
pub struct Packet {
    buffer: Inbound,
}

impl Peer {
    fn input(&mut self) -> &mut Packet {
        let (Owed::Fresh(input) | Owed::Again { input, .. }) = &mut self.inbound;
        input
    }

    pub(super) fn consume(&mut self, at: usize) {
        self.input().buffer.consume(at);
    }
}

#[derive(Clone, Copy)]
enum Stop {
    Partial,
    Fault,
    Undecoded,
}

impl Stream {
    /// docs/spec/sync/link.yaml, Framed
    #[must_use]
    pub fn encode(&mut self, message: &Message) -> Vec<u8> {
        message.encode()
    }

    pub fn append(&mut self, link: u32, bytes: &[u8]) {
        if let Some(peer) = self.links.get_mut(&link) {
            peer.input().buffer.extend(bytes);
        }
    }

    pub fn pending(&self) -> impl Iterator<Item = u32> + '_ {
        self.links
            .iter()
            .filter(|(_, peer)| {
                let buffer = &peer.inbound.input().buffer;
                matches!(peer.greeted, Greeted::Unopened)
                    || !matches!(buffer.peek(buffer.position(), BOUND).0, Next::Partial)
            })
            .map(|(link, _)| *link)
    }

    pub fn incoming(&mut self, link: u32) -> Option<Owed<Packet>> {
        let peer = self.links.get_mut(&link)?;
        Some(std::mem::replace(
            &mut peer.inbound,
            Owed::Fresh(Packet::default()),
        ))
    }

    pub fn returned_incoming(&mut self, link: u32, owed: Owed<Packet>) {
        if let Some(peer) = self.links.get_mut(&link) {
            peer.inbound = owed;
        }
    }

    /// docs/spec/sync/peers.yaml, Verdict
    pub fn read_incoming(
        &self,
        link: u32,
        input: &Packet,
        covers: Option<&dyn storage::room::Covers>,
    ) -> Result<(Moved, Delta), StorageError> {
        let Some(peer) = self.links.get(&link) else {
            return Ok((Moved::default(), Delta::default()));
        };
        let mut messages = Vec::new();
        let mut at = input.buffer.position();
        let stop = loop {
            let (next, end) = input.buffer.peek(at, BOUND);
            at = end;
            match next {
                // docs/spec/sync/peers.yaml, Bounded; docs/spec/patterns.yaml, Contained
                Next::Whole(bytes) => match Message::decode(bytes, self.name()) {
                    Ok(message) => messages.push(message),
                    Err(_) => break Stop::Undecoded,
                },
                Next::Partial => break Stop::Partial,
                Next::Past | Next::Garbled => break Stop::Fault,
            }
        };
        let mut draft = self.reading();
        draft.covers = covers;
        let moved = self.store.rooms().event(|event| {
            Ok(draft
                .lend_in(event, |draft, order| {
                    if matches!(peer.greeted, Greeted::Unopened) {
                        draft.linking(order, link);
                    }
                    let faulted = draft.wired(order, link, messages);
                    match stop {
                        _ if faulted => draft.part(link),
                        Stop::Fault => draft.part(link),
                        Stop::Undecoded => draft.undecoded(link),
                        Stop::Partial => {}
                    }
                    draft.delta.consumed = Some((link, at));
                })?
                .1)
        });
        match moved {
            Ok(moved) => Ok((moved, draft.finish())),
            // docs/spec/storage/end.md, Failed; docs/spec/patterns.yaml, Contained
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
        self.cut(link, Out::Fault { link });
    }

    /// docs/spec/storage/end.md, Failed
    fn undecoded(&mut self, link: u32) {
        self.cut(link, Out::Undecoded { link });
    }

    fn cut(&mut self, link: u32, refusal: Out) {
        if self.connected(link) {
            self.delta.out.push(refusal);
            self.end(link);
        }
    }

    /// docs/spec/sync/peers.yaml, Bounded, Signed, Checked
    fn wired(&mut self, order: &mut Order<'_, '_>, link: u32, messages: Vec<Message>) -> bool {
        for message in messages {
            if let Message::Frame {
                header,
                signature,
                writes,
            } = &message
            {
                let Some(key) = self.members.key(header.author) else {
                    continue;
                };
                let bodied = writes
                    .as_ref()
                    .is_none_or(|writes| body(self.name(), writes) == header.body);
                if !bodied
                    || !seal::roomed_by(key, &header.digest, signature)
                    || writes.as_deref().is_some_and(|writes| !self.fits(writes))
                {
                    return true;
                }
            }
            if self.connected(link) {
                self.message(order, link, message);
                self.proving(order);
            }
        }
        false
    }

    /// docs/spec/sync/peers.yaml, Checked, Projected
    fn fits(&self, writes: &[Named]) -> bool {
        writes.iter().all(|write| {
            self.stream.tables.get(&write.table).is_some_and(|merged| {
                merged.contains(&write.field) == write.own
                    // docs/spec/fields/sealed.yaml, Unindexed
                    || (!write.own && matches!(write.value, None | Some(Value::Bytes(_))))
            })
        })
    }
}
