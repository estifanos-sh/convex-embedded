//! The stream's byte edge: whole messages out, and a link's bytes read into messages in.

use super::types::{Message, Named};
use super::wired::{Wired, body};
use super::{BOUND, Frame, Next, Out, Stream};

impl Stream {
    /// `message` as the wire carries it: its length, then its body, a frame's writes named.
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
                writes: writes.as_deref().map(|writes| self.spoken(header, writes)),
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

    /// docs/spec/sync/peers.yaml, Signed, Bounded, Checked: bytes of `link`'s stream, read as whole
    /// messages behind what it held; each frame checked at the wire, its header's digest the
    /// room's, its signature its author's device key's, its body's digest the header's, and each
    /// write naming a table the device's schema gives the room with its field's kind as that schema
    /// declares it, before [`Self::received`] takes it. A message past the bound, bytes that do not
    /// decode, a frame that does not verify or one malformed against the schema faults the link.
    pub fn bytes(&mut self, link: u32, bytes: &[u8]) {
        self.counts.bytes_in += bytes.len() as u64;
        let Some(far) = self.links.get_mut(&link) else {
            return;
        };
        far.inbound.extend(bytes);
        let mut messages = Vec::new();
        let mut fault = false;
        loop {
            match far.inbound.next(BOUND) {
                Next::Whole(body) => {
                    let Ok(wired) = Wired::decode(body, &self.name) else {
                        fault = true;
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
        far.inbound.settle(&mut self.counts.copied);
        for wired in messages {
            match wired {
                Wired::Message(message) => self.received(link, message),
                Wired::Frame {
                    header,
                    signature,
                    writes,
                } => {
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
                    if !self.links.contains_key(&link) {
                        continue;
                    }
                    let Some(named) = writes else {
                        self.headed(&header, signature);
                        self.proving();
                        continue;
                    };
                    let values = named.iter().map(|write| write.value.clone()).collect();
                    let writes = self.moved.admit(&mut self.cells, self.me, &header, &named);
                    let frame = Frame {
                        header,
                        signature,
                        writes,
                        values,
                    };
                    self.take(Some(link), &frame);
                }
            }
        }
        if fault {
            self.out.push(Out::Fault { link });
            self.unlinked(link);
        }
    }

    /// docs/spec/sync/peers.yaml, Checked, Projected: whether every write names a table whose rows
    /// the room may hold and is a collaborative field's own exactly where the device's schema
    /// declares its field collaborative, so no frame decides a cell's kind or carries a row of a
    /// table naming no audience.
    fn fits(&self, writes: &[Named]) -> bool {
        writes.iter().all(|write| {
            self.tables
                .get(&write.table)
                .is_some_and(|merged| merged.contains(&write.field) == write.own)
        })
    }
}
