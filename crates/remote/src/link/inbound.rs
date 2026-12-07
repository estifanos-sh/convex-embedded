//! A link's bytes not yet read as whole messages (docs/spec/sync/peers.yaml, Bounded).

use value::{Fault, Reader};

/// The next message a link's unread bytes hold.
pub(crate) enum Next<'a> {
    /// A whole message's bytes.
    Whole(&'a [u8]),
    /// Its length, or its bytes, have not all arrived.
    Partial,
    /// Its length is past the bound, or past 64 bits.
    Past,
    /// Its length is no canonical varint.
    Garbled,
}

/// A link's bytes not yet read as whole messages: those from `read` on. A message's length is
/// held against the bound as soon as the length itself has arrived, before any of its bytes are
/// waited for, so what a peer declares never grows the buffer past a message and its length. The
/// read prefix goes once it is at least half the buffer, so each byte moves at most once more than
/// it arrived (docs/spec/principles.yaml, Cost).
#[derive(Default)]
pub(crate) struct Inbound {
    buffer: Vec<u8>,
    read: usize,
}

impl Inbound {
    pub(crate) fn extend(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    /// The next message within `bound` bytes, read past once whole.
    pub(crate) fn next(&mut self, bound: usize) -> Next<'_> {
        let rest = self.buffer.get(self.read..).unwrap_or_default();
        if rest.is_empty() {
            return Next::Partial;
        }
        let mut reader = Reader::new(rest);
        let length = match reader.u64() {
            Ok(length) => length,
            Err(refusal) if refusal.fault == Fault::Truncated => return Next::Partial,
            Err(refusal) if refusal.fault == Fault::NonCanonical => return Next::Garbled,
            Err(_) => return Next::Past,
        };
        let Some(length) = usize::try_from(length)
            .ok()
            .filter(|length| *length <= bound)
        else {
            return Next::Past;
        };
        let start = self.read + reader.at();
        let Some(body) = self.buffer.get(start..start + length) else {
            return Next::Partial;
        };
        self.read = start + length;
        Next::Whole(body)
    }

    /// The read prefix dropped once it is at least half the buffer, the bytes moved added to
    /// `copied`.
    pub(crate) fn settle(&mut self, copied: &mut u64) {
        if self.read == self.buffer.len() {
            self.buffer.clear();
            self.read = 0;
        } else if self.read * 2 >= self.buffer.len() {
            *copied += (self.buffer.len() - self.read) as u64;
            self.buffer.drain(..self.read);
            self.read = 0;
        }
    }
}
