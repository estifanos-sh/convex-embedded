use std::sync::Arc;

use crate::frame::{self, Entry};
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

    /// The log and the entries of every frame it holds, in commit order.
    pub(crate) fn open(
        io: &dyn Io,
        name: &str,
        first: u64,
    ) -> Result<(Self, Vec<Vec<Entry>>), Error> {
        let file = io.open(name)?;
        let size = file.size()?;
        let mut bytes = vec![0; usize::try_from(size).map_err(|_| Error::corrupt("log", "size"))?];
        let read = file.read(0, &mut bytes)?;
        bytes.truncate(read);
        let mut frames = Vec::new();
        let mut at = 0;
        let mut next = first;
        while let Some((entries, length)) = frame::decode(&bytes[at..], next) {
            frames.push(entries);
            at += length;
            next += 1;
        }
        let end = at as u64;
        if end < size {
            file.truncate(end)?;
            file.sync().map_err(|_| Error::Indeterminate)?;
        }
        Ok((Self { file, end, next }, frames))
    }

    pub(crate) fn append(&mut self, entries: &[Entry], durable: bool) -> Result<(), Error> {
        let frame = frame::encode(self.next, entries);
        self.file.write(self.end, &frame)?;
        self.end += frame.len() as u64;
        self.next += 1;
        if durable {
            self.sync()?;
        }
        Ok(())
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
