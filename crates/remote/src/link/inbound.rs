//! docs/spec/sync/peers.yaml, Bounded

use value::{Fault, Reader};

/// docs/spec/sync/link.yaml, Framed
pub(crate) enum Next<'a> {
    /// docs/spec/sync/link.yaml, Framed
    Whole(&'a [u8]),
    /// docs/spec/sync/link.yaml, Framed
    Partial,
    /// docs/spec/sync/peers.yaml, Bounded
    Past,
    /// docs/spec/sync/link.yaml, Framed
    Garbled,
}

/// docs/spec/principles.yaml, Cost
#[derive(Default)]
pub(crate) struct Inbound {
    buffer: Vec<u8>,
    read: usize,
}

impl Inbound {
    pub(crate) fn extend(&mut self, bytes: &[u8]) {
        self.buffer.extend_from_slice(bytes);
    }

    /// docs/spec/sync/link.yaml, Framed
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

    /// docs/spec/sync/link.yaml, Framed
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
