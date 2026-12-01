//! The bench's journal: an engine's batches as frames of one file of its own `Io`, as the store's
//! outbox keeps them (docs/spec/storage/outbox.md, Batch), so a power cut the bench scripts over
//! the `Io`'s writes cuts them as it cuts the outbox's. A frame is its body's length (`u32`), the
//! body (the store, `u64` sequence, `u64` synced mark and the payload) and its checksum (`u32`);
//! a read stops at the first frame whose length or checksum fails, and an open cuts what follows
//! (docs/spec/storage/outbox.md, Tail and Cut). A retire past its last batch empties it, so a
//! store that closed leaves nothing for its next open to read.

use std::sync::{Arc, Mutex, PoisonError};

use crate::{Error, File, Io, Journal};

/// The bytes a frame takes beside its payload.
const ROOM: usize = 4 + 16 + 8 + 8 + 4;

pub(crate) struct Spool {
    file: Arc<dyn File>,
    held: Mutex<Held>,
}

/// Where the next frame goes, and the sequence of the last frame written.
struct Held {
    end: u64,
    last: Option<u64>,
}

impl Spool {
    /// The journal `name` holds in `io`, cut past its last whole frame.
    pub(crate) fn open(io: &dyn Io, name: &str) -> Result<Self, Error> {
        let file = io.open(name)?;
        let bytes = whole(file.as_ref())?;
        let (end, last) = frames(&bytes)
            .last()
            .map_or((0, None), |frame| (frame.end as u64, Some(frame.sequence)));
        if end < bytes.len() as u64 {
            file.truncate(end)?;
            file.order().map_err(|_| Error::Indeterminate)?;
        }
        Ok(Self {
            file,
            held: Mutex::new(Held { end, last }),
        })
    }
}

/// A frame read back: its body's fields and where it ends.
struct Frame<'b> {
    store: &'b [u8],
    sequence: u64,
    synced: u64,
    payload: &'b [u8],
    end: usize,
}

fn whole(file: &dyn File) -> Result<Vec<u8>, Error> {
    let size = usize::try_from(file.size()?).unwrap_or(usize::MAX);
    let mut bytes = vec![0; size];
    let read = file.read(0, &mut bytes)?;
    bytes.truncate(read);
    Ok(bytes)
}

fn number(bytes: &[u8], at: usize) -> Option<u64> {
    Some(u64::from_be_bytes(bytes.get(at..at + 8)?.try_into().ok()?))
}

/// The whole frames `bytes` holds from its start, up to the first that fails.
fn frames(bytes: &[u8]) -> impl Iterator<Item = Frame<'_>> {
    let mut at = 0;
    std::iter::from_fn(move || {
        let length = u32::from_be_bytes(bytes.get(at..at + 4)?.try_into().ok()?) as usize;
        let body = bytes.get(at + 4..(at + 4).checked_add(length)?)?;
        let sum = bytes.get(at + 4 + length..at + 8 + length)?;
        if length < 32 || u32::from_be_bytes(sum.try_into().ok()?) != crate::checksum(body) {
            return None;
        }
        let frame = Frame {
            store: body.get(..16)?,
            sequence: number(body, 16)?,
            synced: number(body, 24)?,
            payload: body.get(32..)?,
            end: at + 8 + length,
        };
        at = frame.end;
        Some(frame)
    })
}

impl Journal for Spool {
    fn append(
        &self,
        store: &[u8; 16],
        sequence: u64,
        synced: u64,
        size: usize,
        encode: &mut dyn FnMut(&mut Vec<u8>),
    ) -> Result<(), Error> {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        let length = u32::try_from(ROOM - 8 + size).map_err(|_| Error::Withdrawn)?;
        let mut frame = Vec::with_capacity(ROOM + size);
        frame.extend_from_slice(&length.to_be_bytes());
        frame.extend_from_slice(store);
        frame.extend_from_slice(&sequence.to_be_bytes());
        frame.extend_from_slice(&synced.to_be_bytes());
        encode(&mut frame);
        let sum = crate::checksum(&frame[4..]);
        frame.extend_from_slice(&sum.to_be_bytes());
        if self.file.write(held.end, &frame).is_err() {
            return Err(match self.file.truncate(held.end) {
                Ok(()) => Error::Withdrawn,
                Err(_) => Error::Indeterminate,
            });
        }
        held.end += frame.len() as u64;
        held.last = Some(sequence);
        Ok(())
    }

    fn sync(&self) -> Result<(), Error> {
        self.file.sync()
    }

    fn order(&self) -> Result<(), Error> {
        self.file.order()
    }

    fn replay(
        &self,
        store: &[u8; 16],
        from: u64,
        apply: &mut dyn FnMut(u64, u64, &[u8]),
    ) -> Result<(), Error> {
        let bytes = whole(self.file.as_ref())?;
        for frame in frames(&bytes) {
            if frame.store == store && frame.sequence >= from {
                apply(frame.sequence, frame.synced, frame.payload);
            }
        }
        Ok(())
    }

    /// A cut that loses the truncate leaves frames below `sequence`, which no replay from it
    /// reads, ahead of those appended after.
    fn retire(&self, _: &[u8; 16], sequence: u64) {
        let mut held = self.held.lock().unwrap_or_else(PoisonError::into_inner);
        if held.last.is_some_and(|last| last < sequence) && self.file.truncate(0).is_ok() {
            *held = Held { end: 0, last: None };
        }
    }
}
