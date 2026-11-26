use std::sync::Arc;

use crate::cipher::{Cipher, NONCE, Stream, TAG};
use crate::frame::{self, Framed, HEADER, Op};
use crate::{Error, File, Io};

/// Where an engine's commits lie when a file the engine does not own holds them: the store's
/// outbox, whose frames each carry one commit's batch beside the calls it committed
/// (docs/spec/storage/outbox.md, Batch). The engine names each batch by its sequence and the
/// first sequence no completed sync covered, as its own log frames do, and the journal seals it.
pub trait Journal: Send + Sync {
    /// Appends the batch `sequence` of store `store`, recording `synced`, its payload `payload`:
    /// one frame, with whatever the journal staged for the same commit. A failed write answers
    /// `Withdrawn` once what it laid is cut, and a failed cut `Indeterminate`.
    fn append(
        &self,
        store: &[u8; 16],
        sequence: u64,
        synced: u64,
        payload: &[u8],
    ) -> Result<(), Error>;
    /// Makes every batch appended so far durable.
    fn sync(&self) -> Result<(), Error>;
    /// Orders every batch appended so far before every later write, on any file.
    fn order(&self) -> Result<(), Error>;
    /// Hands each batch of `store` from sequence `from` on to `apply`, in the order appended:
    /// its sequence, synced mark and payload. Answers the greatest synced mark a batch of
    /// `store` past the first frame that did not read records, or 0: a mark past the last batch
    /// handed says a sync covered a batch that no longer reads (docs/spec/storage/end.md, Torn).
    fn replay(
        &self,
        store: &[u8; 16],
        from: u64,
        apply: &mut dyn FnMut(u64, u64, &[u8]),
    ) -> Result<u64, Error>;
    /// No batch of `store` below `sequence` is replayed again: a fold made it durable in a
    /// segment a published manifest names (docs/spec/storage/outbox.md, Recycled).
    fn retire(&self, store: &[u8; 16], sequence: u64);
}

/// What a log's frames are written to: a file of its own, or a journal another file keeps.
enum Sink {
    File(Arc<dyn File>),
    Journal {
        journal: Arc<dyn Journal>,
        store: [u8; 16],
    },
}

/// Bytes an open reads, and a commit encodes, at a time: a log is replayed through one window,
/// grown only for a frame longer than it, and a frame is written in parts of about this size, so
/// neither holds a whole log or a second copy of a large batch.
const WINDOW: usize = 64 * 1024;

/// One generation of the commit log. Opening it replays the prefix of frames that open, with
/// consecutive sequences, then cuts off whatever follows, durably, so a later append can never
/// land in front of a stale frame that would parse as its successor; a failed frame a later one
/// vouches for is `Corrupt` (docs/spec/storage/end.md, Torn).
pub(crate) struct Log {
    sink: Sink,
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
    /// The window every frame is encoded and sealed in, kept from one commit to the next.
    window: Vec<u8>,
    cipher: Arc<Cipher>,
    /// The salt the frames since the last one that carried it are sealed under: nothing until a
    /// frame lands, so the first frame of a new, recycled, emptied or reopened log, and the one
    /// after a withdrawn write, carries a fresh one (docs/spec/storage/cipher.md, Nonce).
    salt: Option<[u8; NONCE]>,
}

/// The bytes of a log an open has read and not yet replayed: `bytes` starts at `start`.
struct Window {
    bytes: Vec<u8>,
    start: u64,
}

impl Window {
    /// The frame at `at` when the file of `size` bytes holds it whole: its header's length,
    /// which a torn header may garble, never reads past the file.
    fn frame(&mut self, file: &dyn File, at: u64, size: u64) -> Result<Option<&mut [u8]>, Error> {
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
        Ok(self.bytes.get_mut(from..from + whole))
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
        cipher: &Arc<Cipher>,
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
        let mut salt = None;
        while let Some(bytes) = window.frame(file.as_ref(), end, size)? {
            let spans = frame::spans(bytes).unwrap_or(usize::MAX) as u64;
            let Some((ops, length, synced)) = frame::decode(bytes, next, &mut salt, cipher) else {
                if Self::covered(
                    &mut window,
                    file.as_ref(),
                    end.saturating_add(spans),
                    next,
                    size,
                )? {
                    return Err(Error::corrupt(
                        "log frame",
                        format!("frame {next} of {name} fails, and a later one's sync covered it"),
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
            sink: Sink::File(file),
            end,
            held: end,
            next,
            synced,
            durable,
            window: Vec::new(),
            cipher: Arc::clone(cipher),
            salt: None,
        })
    }

    /// The log of store `store` whose frames `journal` keeps: its next frame, the bytes its
    /// frames since its first already take, and the first frame no sync is known to cover. A
    /// generation is a span of the journal's batches, not a file.
    pub(crate) fn journaled(
        journal: &Arc<dyn Journal>,
        store: [u8; 16],
        (next, end, durable): (u64, u64, u64),
        cipher: &Arc<Cipher>,
    ) -> Self {
        Self {
            sink: Sink::Journal {
                journal: Arc::clone(journal),
                store,
            },
            end,
            held: end,
            next,
            synced: Some(0),
            durable,
            window: Vec::new(),
            cipher: Arc::clone(cipher),
            salt: None,
        }
    }

    /// The next generation's log, its first frame `first`: a fresh file named `name`, or the
    /// journal this log's frames go to.
    pub(crate) fn following(&self, io: &dyn Io, name: &str, first: u64) -> Result<Self, Error> {
        match &self.sink {
            Sink::File(_) => Self::open(io, name, first, &self.cipher, &mut |_| {}),
            Sink::Journal { journal, store } => Ok(Self::journaled(
                journal,
                *store,
                (first, 0, self.durable),
                &self.cipher,
            )),
        }
    }

    /// Lets the journal drop every batch `manifest` no longer replays: those below its frozen
    /// log's first frame, or its live log's when no fold is under way.
    pub(crate) fn retire(&self, manifest: &crate::manifest::Manifest) {
        if let Sink::Journal { journal, store } = &self.sink {
            journal.retire(
                store,
                manifest.frozen.map_or(manifest.first, |(_, first)| first),
            );
        }
    }

    /// Whether a journal keeps this log's frames, so no file of its own exists.
    pub(crate) const fn journal(&self) -> bool {
        matches!(self.sink, Sink::Journal { .. })
    }

    /// The bytes a frame of `size` payload bytes takes, its header and tag beside it.
    pub(crate) const fn spanned(size: usize) -> usize {
        HEADER + size + TAG
    }

    /// Whether a frame after the one `failed` records a sync that covered it: the frames from `at`
    /// on that are whole and number on from it, each read by its header ([`frame::stamped`]). A
    /// frame records the first one no completed sync covered, never past itself, so one that
    /// records a later one was written after a sync made `failed` durable.
    fn covered(
        window: &mut Window,
        file: &dyn File,
        mut at: u64,
        failed: u64,
        size: u64,
    ) -> Result<bool, Error> {
        let mut next = failed.saturating_add(1);
        while let Some(bytes) = window.frame(file, at, size)? {
            let (Some((sequence, synced)), Some(spans)) =
                (frame::stamped(bytes), frame::spans(bytes))
            else {
                break;
            };
            if sequence != next || synced > sequence {
                break;
            }
            if synced > failed {
                return Ok(true);
            }
            at = at.saturating_add(spans as u64);
            next = next.saturating_add(1);
        }
        Ok(false)
    }

    /// Appends `ops`, whose payload is `size` bytes, as one frame. A failed write answers `Withdrawn` once its frame is cut, and
    /// a failed sync or cut `Indeterminate`.
    pub(crate) fn append(&mut self, ops: &[Op], size: usize, durable: bool) -> Result<(), Error> {
        let spans = match &self.sink {
            Sink::File(file) => {
                let file = Arc::clone(file);
                let Ok(spans) = self.write(&file, ops, size) else {
                    // A write that reports failure may have landed in part or whole, and a later
                    // sync would make it durable behind the caller's back: cut it, or end the
                    // engine when even the cut fails.
                    self.held = self.end;
                    return Err(match file.truncate(self.end) {
                        Ok(()) => Error::Withdrawn,
                        Err(_) => Error::Indeterminate,
                    });
                };
                spans
            }
            Sink::Journal { journal, store } => {
                let mut out = std::mem::take(&mut self.window);
                out.clear();
                out.reserve(size);
                for op in ops {
                    if let Some(second) = frame::head(&mut out, op) {
                        out.extend_from_slice(second);
                    }
                }
                let appended = journal.append(store, self.next, self.durable, &out);
                self.window = out;
                appended?;
                Self::spanned(size)
            }
        };
        self.end += spans as u64;
        self.held = self.held.max(self.end);
        self.next += 1;
        if durable {
            self.sync()?;
        }
        Ok(())
    }

    /// Writes `ops`, whose payload is `size` bytes, as one frame at the log's end, encoded and
    /// sealed a window at a time; a value longer than the window has left goes through it in
    /// parts. A frame that fits one window is one write. A longer one has its header written last:
    /// until then no replay takes the parts written as a frame. Answers the bytes the frame spans.
    /// A salt a frame drew is kept only once its write lands, so no sequence is sealed twice under
    /// one salt.
    fn write(&mut self, file: &Arc<dyn File>, ops: &[Op], size: usize) -> Result<usize, Error> {
        let mut out = std::mem::take(&mut self.window);
        out.clear();
        let carries = self.salt.is_none();
        let salt = self.salt.take().unwrap_or_else(|| self.cipher.salt());
        let (header, head) = frame::header(size, self.next, self.durable, carries.then_some(&salt));
        let written = self.frame(file.as_ref(), &mut out, ops, size, &header[..head], salt);
        self.window = out;
        written?;
        self.salt = Some(salt);
        Ok(head + size + TAG)
    }

    fn frame(
        &self,
        file: &dyn File,
        out: &mut Vec<u8>,
        ops: &[Op],
        size: usize,
        header: &[u8],
        salt: [u8; NONCE],
    ) -> Result<(), Error> {
        let nonce = Cipher::at(salt, self.next);
        #[cfg(feature = "bench")]
        crate::counted::AEAD.seal(&nonce);
        let mut stream = self
            .cipher
            .stream(&frame::data(&self.cipher, header), &nonce);
        out.reserve((header.len() + size).min(WINDOW) + TAG);
        out.extend_from_slice(header);
        let mut at = self.end;
        for op in ops {
            if let Some(mut second) = frame::head(out, op) {
                loop {
                    let take = WINDOW.saturating_sub(out.len()).min(second.len());
                    out.extend_from_slice(&second[..take]);
                    second = &second[take..];
                    if second.is_empty() {
                        break;
                    }
                    self.part(file, out, &mut at, &mut stream, header.len())?;
                }
            }
            if out.len() >= WINDOW {
                self.part(file, out, &mut at, &mut stream, header.len())?;
            }
        }
        if at == self.end {
            stream.seal(&self.cipher, &mut out[header.len()..]);
            out.extend_from_slice(&stream.finish());
            return file.write(self.end, out);
        }
        stream.seal(&self.cipher, out);
        out.extend_from_slice(&stream.finish());
        file.write(at, out)?;
        file.write(self.end, header)
    }

    /// Seals and writes the frame bytes `out` holds at `at`, past its `head` header bytes when
    /// they start the frame.
    fn part(
        &self,
        file: &dyn File,
        out: &mut Vec<u8>,
        at: &mut u64,
        stream: &mut Stream,
        head: usize,
    ) -> Result<(), Error> {
        let skip = if *at == self.end { head } else { 0 };
        let bytes = &mut out[skip..];
        if !bytes.is_empty() {
            stream.seal(&self.cipher, bytes);
            file.write(*at + skip as u64, bytes)?;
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
            sink: self.sink,
            end: 0,
            held: self.held,
            next: first,
            synced: Some(0),
            durable: first,
            window: self.window,
            cipher: self.cipher,
            salt: None,
        }
    }

    /// The zeros the file holds past the last frame.
    pub(crate) const fn ahead(&self) -> u64 {
        match self.sink {
            Sink::File(_) => self.held - self.end,
            // The journal keeps its own zeros ahead (docs/spec/storage/outbox.md, Reserve).
            Sink::Journal { .. } => u64::MAX,
        }
    }

    /// Writes `bytes` of zeros past what the file holds, in one write. A frame written into them
    /// grows no file, which on APFS is a metadata transaction that waits behind every other
    /// process's sync on the volume (milliseconds while any syncs, against microseconds for a
    /// write the file already holds). Zeros never parse as a frame, so they need no sync and an
    /// open cuts them as it cuts any tail that holds no frame.
    pub(crate) fn reserve(&mut self, bytes: usize) -> Result<(), Error> {
        let Sink::File(file) = &self.sink else {
            return Ok(());
        };
        file.write(self.held, &vec![0; bytes])?;
        self.held += bytes as u64;
        Ok(())
    }

    /// Orders the log's writes before every later write, as a freeze needs before a manifest
    /// names the next log; only a fence's [`Self::sync`] makes them durable.
    pub(crate) fn order(&self) -> Result<(), Error> {
        match &self.sink {
            Sink::File(file) => file.order(),
            Sink::Journal { journal, .. } => journal.order(),
        }
        .map_err(|_| Error::Indeterminate)
    }

    /// docs/spec/storage/close.md, Steps: a failure here is the next open's to pass over.
    pub(crate) fn empty(&mut self) {
        let emptied = match &self.sink {
            Sink::File(file) => file.truncate(0).is_ok(),
            Sink::Journal { journal, store } => {
                journal.retire(store, self.next);
                true
            }
        };
        if emptied {
            self.end = 0;
            self.held = 0;
            self.synced = Some(0);
            self.salt = None;
        }
    }

    pub(crate) fn sync(&mut self) -> Result<(), Error> {
        if self.synced == Some(self.end) {
            return Ok(());
        }
        match &self.sink {
            Sink::File(file) => file.sync(),
            Sink::Journal { journal, .. } => journal.sync(),
        }
        .map_err(|_| Error::Indeterminate)?;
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
