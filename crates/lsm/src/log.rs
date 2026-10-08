use std::sync::Arc;

use crate::frame::{self, Framed, Held, Op, Place, HEADER, SEPARATE};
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
    pub(crate) fn open(io: &dyn Io, name: &str, first: u64) -> Result<(Self, Layer<Held>), Error> {
        let file = io.open(name)?;
        let size = file.size()?;
        let mut bytes = vec![0; usize::try_from(size).map_err(|_| Error::corrupt("log", "size"))?];
        let read = file.read(0, &mut bytes)?;
        bytes.truncate(read);
        let mut memtable = Layer::default();
        let mut at = 0;
        let mut next = first;
        while let Some((ops, length)) = frame::decode(&bytes[at..], next) {
            for op in ops {
                match op {
                    Framed::Write(key, value, place) => memtable.write(
                        key.to_vec(),
                        if value.len() < SEPARATE {
                            Held::Value(value.to_vec())
                        } else {
                            Self::held(at as u64, place, value.len())
                        },
                    ),
                    Framed::Delete(key) => memtable.delete(key.to_vec()),
                    Framed::Range(lower, upper) => {
                        memtable.delete_range(lower.to_vec(), upper.to_vec());
                    }
                }
            }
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

    /// Where a value of `len` bytes at `at` in the frame written at `base` sits in the log.
    fn held(base: u64, at: usize, len: usize) -> Held {
        Held::At(Place {
            at: base + at as u64,
            len: frame::length(len),
        })
    }

    /// Applies one frame, written at `base`, to `memtable`.
    fn apply(memtable: &mut Layer<Held>, base: u64, ops: Vec<Op>) {
        let mut at = HEADER;
        for op in ops {
            let place = frame::place(&mut at, &op);
            match op {
                Op::Write(key, value) if value.len() < SEPARATE => {
                    memtable.write(key, Held::Value(value));
                }
                Op::Write(key, value) => memtable.write(key, Self::held(base, place, value.len())),
                Op::Delete(key) => memtable.delete(key),
                Op::Range(lower, upper) => memtable.delete_range(lower, upper),
            }
        }
    }

    /// Appends `ops` as one frame and applies them to `memtable`. A failed write answers
    /// `Withdrawn` once its frame is cut, and a failed sync or cut `Indeterminate`.
    pub(crate) fn append(
        &mut self,
        ops: Vec<Op>,
        memtable: &mut Layer<Held>,
        durable: bool,
    ) -> Result<(), Error> {
        let frame = frame::encode(self.next, &ops);
        if self.file.write(self.end, &frame).is_err() {
            // A write that reports failure may have landed in part or whole, and a later sync
            // would make it durable behind the caller's back: cut it, or end the engine when even
            // the cut fails.
            return Err(match self.file.truncate(self.end) {
                Ok(()) => Error::Withdrawn,
                Err(_) => Error::Indeterminate,
            });
        }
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
