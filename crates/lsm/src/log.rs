use std::sync::Arc;

use crate::checksum::Running;
use crate::frame::{self, Framed, Op, Place, HEADER};
use crate::memtable::Memtable;
use crate::{Error, File, Io};

/// Bytes an open reads, and a commit encodes, at a time: a log is replayed through one window,
/// grown only for a frame longer than it, and a frame is written in parts of about this size, so
/// neither holds a whole log or a second copy of a large batch. It is load-bearing beyond the
/// log: [`room`] derives from it the size a store chunks file bytes at, which the store's layout
/// names, so changing it rotates every store layout built on it.
const WINDOW: usize = 64 * 1024;

/// The longest value a commit of one write under a key of `key` bytes can carry while its frame
/// still fits one [`WINDOW`]: it is encoded in one part and replayed without growing the window.
#[must_use]
pub fn room(key: usize) -> usize {
    let payload = WINDOW.saturating_sub(HEADER + 1 + frame::width(key) + key);
    let mut value = payload.saturating_sub(frame::width(payload));
    while value > 0 && value + frame::width(value) > payload {
        value -= 1;
    }
    value
}

/// One generation of the commit log. Opening it replays the checksum-valid prefix of frames with
/// consecutive sequences, then cuts off whatever follows, durably, so a later append can never
/// land in front of a stale frame that would parse as its successor.
pub(crate) struct Log {
    file: Arc<dyn File>,
    end: u64,
    next: u64,
    /// The end the log was last synced to: a sync with nothing past it has nothing to make
    /// durable, so every fence after one sync, until the next commit, is answered by it.
    synced: u64,
}

/// The bytes of a log an open has read and not yet replayed: `bytes` starts at `start`.
struct Window {
    bytes: Vec<u8>,
    start: u64,
}

impl Window {
    /// The frame at `at` when the file of `size` bytes holds it whole: its header's length,
    /// which a torn header may garble, never reads past the file.
    fn frame(&mut self, file: &dyn File, at: u64, size: u64) -> Result<Option<&[u8]>, Error> {
        if !self.fill(file, at, HEADER, size)? {
            return Ok(None);
        }
        let from = usize::try_from(at - self.start).unwrap_or(usize::MAX);
        let mut length = [0; 4];
        length.copy_from_slice(&self.bytes[from..from + 4]);
        let Some(whole) = usize::try_from(u32::from_le_bytes(length))
            .ok()
            .and_then(|payload| payload.checked_add(HEADER))
        else {
            return Ok(None);
        };
        if !self.fill(file, at, whole, size)? {
            return Ok(None);
        }
        let from = usize::try_from(at - self.start).unwrap_or(usize::MAX);
        Ok(self.bytes.get(from..from + whole))
    }

    /// Makes the window hold `need` bytes from `at`, reading on from what it holds: answers
    /// whether the file has them.
    fn fill(&mut self, file: &dyn File, at: u64, need: usize, size: u64) -> Result<bool, Error> {
        let from = usize::try_from(at - self.start).unwrap_or(usize::MAX);
        if from
            .checked_add(need)
            .is_some_and(|end| end <= self.bytes.len())
        {
            return Ok(true);
        }
        let left = usize::try_from(size.saturating_sub(at)).unwrap_or(usize::MAX);
        if need > left {
            return Ok(false);
        }
        self.bytes.drain(..from.min(self.bytes.len()));
        self.start = at;
        let held = self.bytes.len();
        self.bytes.resize(need.max(WINDOW).min(left), 0);
        let read = file.read(at + held as u64, &mut self.bytes[held..])?;
        self.bytes.truncate(held + read);
        Ok(self.bytes.len() >= need)
    }
}

impl Log {
    pub(crate) fn name(base: &str, generation: u64) -> String {
        format!("{base}.log.{generation}")
    }

    /// The log, and a memtable of every frame it holds applied in commit order.
    pub(crate) fn open(io: &dyn Io, name: &str, first: u64) -> Result<(Self, Memtable), Error> {
        let file = io.open(name)?;
        let size = file.size()?;
        let mut window = Window {
            bytes: Vec::new(),
            start: 0,
        };
        let mut memtable = Memtable::default();
        let mut end = 0;
        let mut next = first;
        while let Some(bytes) = window.frame(file.as_ref(), end, size)? {
            let Some((ops, length)) = frame::decode(bytes, next) else {
                break;
            };
            for op in ops {
                match op {
                    Framed::Write(key, value, place) => {
                        memtable.write(key, Some(Self::place(end, place, value.len())));
                    }
                    Framed::Delete(key) => memtable.write(key, None),
                    Framed::Range(lower, upper) => memtable.delete_range(lower, upper),
                }
            }
            end += length as u64;
            next += 1;
        }
        drop(window);
        // Bytes an earlier run wrote may still be in the page cache alone, so the first fence
        // syncs them, unless the cut synced them here.
        let mut synced = 0;
        if end < size {
            file.truncate(end)?;
            file.sync().map_err(|_| Error::Indeterminate)?;
            synced = end;
        }
        Ok((
            Self {
                file,
                end,
                next,
                synced,
            },
            memtable,
        ))
    }

    /// Where a value of `len` bytes at `at` in the frame written at `base` sits in the log.
    fn place(base: u64, at: usize, len: usize) -> Place {
        Place {
            at: base + at as u64,
            len: frame::length(len),
        }
    }

    /// Applies one frame, written at `base`, to `memtable`.
    fn apply(memtable: &mut Memtable, base: u64, ops: &[Op]) {
        let mut at = HEADER;
        for op in ops {
            let place = frame::place(&mut at, op);
            match op {
                Op::Write(key, value) => {
                    memtable.write(key, Some(Self::place(base, place, value.len())));
                }
                Op::Delete(key) => memtable.write(key, None),
                Op::Range(lower, upper) => memtable.delete_range(lower, upper),
            }
        }
    }

    /// Appends `ops` as one frame and applies them to `memtable`. A failed write answers
    /// `Withdrawn` once its frame is cut, and a failed sync or cut `Indeterminate`.
    pub(crate) fn append(
        &mut self,
        ops: &[Op],
        memtable: &mut Memtable,
        durable: bool,
    ) -> Result<(), Error> {
        let size = frame::size(ops);
        if self.write(ops, size).is_err() {
            // A write that reports failure may have landed in part or whole, and a later sync
            // would make it durable behind the caller's back: cut it, or end the engine when even
            // the cut fails.
            return Err(match self.file.truncate(self.end) {
                Ok(()) => Error::Withdrawn,
                Err(_) => Error::Indeterminate,
            });
        }
        let base = self.end;
        self.end += (HEADER + size) as u64;
        self.next += 1;
        if durable {
            self.sync()?;
        }
        Self::apply(memtable, base, ops);
        Ok(())
    }

    /// Writes `ops`, whose payload is `size` bytes, as one frame at the log's end, encoded a
    /// window at a time; a value longer than the window has left is written from its operation.
    /// A frame that fits one window is one write. A longer one has its header, which holds the
    /// checksum, written last: until then no replay takes the parts written as a frame.
    fn write(&self, ops: &[Op], size: usize) -> Result<(), Error> {
        let mut header = frame::header(size, self.next);
        let mut sum = Running::new();
        sum.feed(&header[8..]);
        let mut out = Vec::with_capacity((HEADER + size).min(WINDOW));
        out.extend_from_slice(&header);
        let mut at = self.end;
        for op in ops {
            if let Some(second) = frame::head(&mut out, op) {
                if out.len() + second.len() <= WINDOW {
                    out.extend_from_slice(second);
                } else {
                    self.part(&mut out, &mut at, &mut sum)?;
                    self.file.write(at, second)?;
                    sum.feed(second);
                    at += second.len() as u64;
                }
            }
            if out.len() >= WINDOW {
                self.part(&mut out, &mut at, &mut sum)?;
            }
        }
        if at == self.end {
            sum.feed(&out[HEADER..]);
            out[4..8].copy_from_slice(&sum.finish().to_le_bytes());
            return self.file.write(self.end, &out);
        }
        self.part(&mut out, &mut at, &mut sum)?;
        header[4..8].copy_from_slice(&sum.finish().to_le_bytes());
        self.file.write(self.end, &header)
    }

    /// Writes the frame bytes `out` holds at `at`, past the header when they start the frame.
    fn part(&self, out: &mut Vec<u8>, at: &mut u64, sum: &mut Running) -> Result<(), Error> {
        let skip = if *at == self.end { HEADER } else { 0 };
        let bytes = &out[skip..];
        if !bytes.is_empty() {
            self.file.write(*at + skip as u64, bytes)?;
            sum.feed(bytes);
        }
        *at += out.len() as u64;
        out.clear();
        Ok(())
    }

    /// The value at `place`.
    pub(crate) fn read(&self, place: Place) -> Result<Vec<u8>, Error> {
        let mut value = Vec::new();
        self.read_into(place, &mut value)?;
        Ok(value)
    }

    /// The value at `place`, into `value`, whose allocation a caller reading many reuses.
    pub(crate) fn read_into(&self, place: Place, value: &mut Vec<u8>) -> Result<(), Error> {
        value.clear();
        value.resize(place.len as usize, 0);
        if self.file.read(place.at, value)? != value.len() {
            return Err(Error::corrupt("log", "a value past the log's end"));
        }
        Ok(())
    }

    pub(crate) fn sync(&mut self) -> Result<(), Error> {
        if self.synced == self.end {
            return Ok(());
        }
        self.file.sync().map_err(|_| Error::Indeterminate)?;
        self.synced = self.end;
        Ok(())
    }

    pub(crate) fn next(&self) -> u64 {
        self.next
    }

    pub(crate) fn size(&self) -> u64 {
        self.end
    }
}
