use std::sync::Arc;

use crate::frame::{self, Op, Place};
use crate::range::Layer;
use crate::{Error, File, Io};

/// One generation of the commit log. Opening it replays the checksum-valid prefix of frames with
/// consecutive sequences, then cuts off whatever follows, durably, so a later append can never
/// land in front of a stale frame that would parse as its successor.
pub(crate) struct Log {
    file: Arc<dyn File>,
    end: u64,
    next: u64,
}

impl Log {
    pub(crate) fn name(base: &str, generation: u64) -> String {
        format!("{base}.log.{generation}")
    }

    /// The log, and a memtable of every frame it holds applied in commit order.
    pub(crate) fn open(io: &dyn Io, name: &str, first: u64) -> Result<(Self, Layer<Place>), Error> {
        let file = io.open(name)?;
        let size = file.size()?;
        let mut bytes = vec![0; usize::try_from(size).map_err(|_| Error::corrupt("log", "size"))?];
        let read = file.read(0, &mut bytes)?;
        bytes.truncate(read);
        let mut memtable = Layer::default();
        let mut at = 0;
        let mut next = first;
        while let Some((ops, length)) = frame::decode(&bytes[at..], next) {
            Self::apply(&mut memtable, at as u64, ops);
            at += length;
            next += 1;
        }
        let end = at as u64;
        if end < size {
            file.truncate(end)?;
            file.sync().map_err(|_| Error::Indeterminate)?;
        }
        Ok((Self { file, end, next }, memtable))
    }

    /// Applies one frame, written at `base`, to `memtable`.
    fn apply(memtable: &mut Layer<Place>, base: u64, ops: Vec<Op>) {
        let places: Vec<_> = frame::places(&ops).collect();
        for (op, place) in ops.into_iter().zip(places) {
            match (op, place) {
                (Op::Write(key, _), Some((at, len))) => memtable.write(
                    key,
                    Place {
                        at: base + at as u64,
                        len,
                    },
                ),
                (Op::Delete(key), _) | (Op::Write(key, _), None) => memtable.delete(key),
                (Op::Range(lower, upper), _) => memtable.delete_range(lower, upper),
            }
        }
    }

    /// Appends `ops` as one frame and applies them to `memtable`.
    pub(crate) fn append(
        &mut self,
        ops: Vec<Op>,
        memtable: &mut Layer<Place>,
        durable: bool,
    ) -> Result<(), Error> {
        let frame = frame::encode(self.next, &ops);
        self.file.write(self.end, &frame)?;
        let base = self.end;
        self.end += frame.len() as u64;
        self.next += 1;
        if durable {
            self.sync()?;
        }
        Self::apply(memtable, base, ops);
        Ok(())
    }

    /// The value at `place`.
    pub(crate) fn read(&self, place: Place) -> Result<Vec<u8>, Error> {
        let mut value = vec![0; place.len as usize];
        if self.file.read(place.at, &mut value)? != value.len() {
            return Err(Error::corrupt("log", "a value past the log's end"));
        }
        Ok(value)
    }

    pub(crate) fn sync(&self) -> Result<(), Error> {
        self.file.sync().map_err(|_| Error::Indeterminate)
    }

    pub(crate) fn next(&self) -> u64 {
        self.next
    }

    pub(crate) fn size(&self) -> u64 {
        self.end
    }
}
