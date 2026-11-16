use std::sync::Arc;

use crate::checksum::Running;
use crate::frame::{self, Framed, HEADER, Op};
use crate::{Error, File, Io};

/// Bytes an open reads, and a commit encodes, at a time: a log is replayed through one window,
/// grown only for a frame longer than it, and a frame is written in parts of about this size, so
/// neither holds a whole log or a second copy of a large batch.
const WINDOW: usize = 64 * 1024;

/// One generation of the commit log. Opening it replays the checksum-valid prefix of frames with
/// consecutive sequences, then cuts off whatever follows, durably, so a later append can never
/// land in front of a stale frame that would parse as its successor; a failed frame a later one
/// vouches for is `Corrupt` (docs/spec/storage/end.md, Torn).
pub(crate) struct Log {
    file: Arc<dyn File>,
    end: u64,
    /// The bytes the file holds: its frames, then the zeros [`Self::reserve`] wrote past them.
    held: u64,
    next: u64,
    /// The end the log was last synced to: a sync with nothing past it has nothing to make
    /// durable, so every fence after one sync, until the next commit, is answered by it. Nothing
    /// while an earlier log's writes are owed a sync ([`Self::inherit`]).
    synced: Option<u64>,
    /// The sequence of the first frame no completed sync covered, which every frame records.
    durable: u64,
    /// The window every frame is encoded in, kept from one commit to the next.
    window: Vec<u8>,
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
        let Some(whole) = frame::spans(&self.bytes[from..]) else {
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

    /// The log, handing each operation of every frame it holds to `apply`, in commit order.
    pub(crate) fn open(
        io: &dyn Io,
        name: &str,
        first: u64,
        apply: &mut dyn FnMut(Framed<'_>),
    ) -> Result<Self, Error> {
        let file = io.open(name)?;
        let size = file.size()?;
        let mut window = Window {
            bytes: Vec::new(),
            start: 0,
        };
        let mut end = 0;
        let mut next = first;
        let mut durable = first;
        while let Some(bytes) = window.frame(file.as_ref(), end, size)? {
            let Some((ops, length, synced)) = frame::decode(bytes, next) else {
                let spans = frame::spans(bytes).unwrap_or(usize::MAX) as u64;
                if Self::covered(
                    &mut window,
                    file.as_ref(),
                    end.saturating_add(spans),
                    next,
                    size,
                )? {
                    return Err(Error::corrupt(
                        "log frame",
                        format!("frame {next} of {name} fails, and the next one's sync covered it"),
                    ));
                }
                break;
            };
            for op in ops {
                apply(op);
            }
            end += length as u64;
            next += 1;
            durable = durable.max(synced);
        }
        drop(window);
        // Bytes an earlier run wrote may still be in the page cache alone, so the first fence
        // syncs them; the cut only orders itself before the next frame written.
        let synced = Some(0);
        if end < size {
            file.truncate(end)?;
            file.order().map_err(|_| Error::Indeterminate)?;
        }
        Ok(Self {
            file,
            end,
            held: end,
            next,
            synced,
            durable,
            window: Vec::new(),
        })
    }

    fn covered(
        window: &mut Window,
        file: &dyn File,
        at: u64,
        failed: u64,
        size: u64,
    ) -> Result<bool, Error> {
        let Some(bytes) = window.frame(file, at, size)? else {
            return Ok(false);
        };
        Ok(frame::decode(bytes, failed + 1).is_some_and(|(_, _, synced)| synced > failed))
    }

    /// Appends `ops`, whose payload is `size` bytes, as one frame. A failed write answers `Withdrawn` once its frame is cut, and
    /// a failed sync or cut `Indeterminate`.
    pub(crate) fn append(&mut self, ops: &[Op], size: usize, durable: bool) -> Result<(), Error> {
        if self.write(ops, size).is_err() {
            // A write that reports failure may have landed in part or whole, and a later sync
            // would make it durable behind the caller's back: cut it, or end the engine when even
            // the cut fails.
            self.held = self.end;
            return Err(match self.file.truncate(self.end) {
                Ok(()) => Error::Withdrawn,
                Err(_) => Error::Indeterminate,
            });
        }
        self.end += (HEADER + size) as u64;
        self.held = self.held.max(self.end);
        self.next += 1;
        if durable {
            self.sync()?;
        }
        Ok(())
    }

    /// Writes `ops`, whose payload is `size` bytes, as one frame at the log's end, encoded a
    /// window at a time; a value longer than the window has left is written from its operation.
    /// A frame that fits one window is one write. A longer one has its header, which holds the
    /// checksum, written last: until then no replay takes the parts written as a frame.
    fn write(&mut self, ops: &[Op], size: usize) -> Result<(), Error> {
        let mut out = std::mem::take(&mut self.window);
        out.clear();
        let written = self.frame(&mut out, ops, size);
        self.window = out;
        written
    }

    fn frame(&self, out: &mut Vec<u8>, ops: &[Op], size: usize) -> Result<(), Error> {
        let mut header = frame::header(size, self.next, self.durable);
        let mut sum = Running::new();
        sum.feed(&header[8..]);
        out.reserve((HEADER + size).min(WINDOW));
        out.extend_from_slice(&header);
        let mut at = self.end;
        for op in ops {
            if let Some(second) = frame::head(out, op) {
                if out.len() + second.len() <= WINDOW {
                    out.extend_from_slice(second);
                } else {
                    self.part(out, &mut at, &mut sum)?;
                    self.file.write(at, second)?;
                    sum.feed(second);
                    at += second.len() as u64;
                }
            }
            if out.len() >= WINDOW {
                self.part(out, &mut at, &mut sum)?;
            }
        }
        if at == self.end {
            sum.feed(&out[HEADER..]);
            out[4..8].copy_from_slice(&sum.finish().to_le_bytes());
            return self.file.write(self.end, out);
        }
        self.part(out, &mut at, &mut sum)?;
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

    /// This log's file as the log whose first frame is `first`, its frames overwritten from the
    /// start and the file's bytes held as zeros are: an old frame carries a sequence before
    /// `first`, so an open stops at it as at a torn one (docs/spec/storage/maintenance.md,
    /// Recycle).
    pub(crate) fn recycle(self, first: u64) -> Self {
        Self {
            file: self.file,
            end: 0,
            held: self.held,
            next: first,
            synced: Some(0),
            durable: first,
            window: self.window,
        }
    }

    /// The zeros the file holds past the last frame.
    pub(crate) const fn ahead(&self) -> u64 {
        self.held - self.end
    }

    /// Writes `bytes` of zeros past what the file holds, in one write. A frame written into them
    /// grows no file, which on APFS is a metadata transaction that waits behind every other
    /// process's sync on the volume (milliseconds while any syncs, against microseconds for a
    /// write the file already holds). Zeros never parse as a frame, so they need no sync and an
    /// open cuts them as it cuts any tail that holds no frame.
    pub(crate) fn reserve(&mut self, bytes: usize) -> Result<(), Error> {
        self.file.write(self.held, &vec![0; bytes])?;
        self.held += bytes as u64;
        Ok(())
    }

    /// Orders the log's writes before every later write, as a freeze needs before a manifest
    /// names the next log; only a fence's [`Self::sync`] makes them durable.
    pub(crate) fn order(&self) -> Result<(), Error> {
        self.file.order().map_err(|_| Error::Indeterminate)
    }

    /// docs/spec/storage/close.md, Steps: a failure here is the next open's to pass over.
    pub(crate) fn empty(&mut self) {
        if self.file.truncate(0).is_ok() {
            self.end = 0;
            self.held = 0;
            self.synced = Some(0);
        }
    }

    pub(crate) fn sync(&mut self) -> Result<(), Error> {
        if self.synced == Some(self.end) {
            return Ok(());
        }
        self.file.sync().map_err(|_| Error::Indeterminate)?;
        self.synced = Some(self.end);
        self.durable = self.next;
        Ok(())
    }

    /// Owes this log's next sync for `earlier`'s writes no sync covered. A freeze only orders the
    /// log it retires: on Apple that is `F_BARRIERFSYNC`, which the next full sync of any file
    /// makes durable, and a fold may delete that log before a fence, so the fence that follows
    /// syncs this one even when nothing was appended to it.
    pub(crate) fn inherit(&mut self, earlier: &Self) {
        if earlier.synced != Some(earlier.end) {
            self.synced = None;
        }
    }

    /// Owes the next sync for writes no sync of this log covers, made on other files.
    pub(crate) const fn owe(&mut self) {
        self.synced = None;
    }

    pub(crate) fn next(&self) -> u64 {
        self.next
    }

    pub(crate) fn size(&self) -> u64 {
        self.end
    }
}
