//! docs/spec/storage/outbox.md, Shelved, Restored

use super::file::AROUND;
use super::file::Reader;
use super::file::Seal;
use super::item::Keep;
use super::unreadable;
use crate::error::StorageError;
use std::sync::Arc;

/// docs/spec/storage/outbox.md, Damaged
type ReadItem<'r, T> = dyn FnMut(&[u8], &str, bool) -> Option<(T, u64)> + 'r;

/// docs/spec/storage/outbox.md, Items, Shelved
pub struct Items {
    reader: Reader,
    runs: Vec<(u64, u64)>,
    pub(super) identity: String,
    pub(super) whole: bool,
    run: usize,
    from: u64,
    end: u64,
    rest: u64,
    open: bool,
    pub damaged: Vec<(u64, u64)>,
}

impl Items {
    pub(super) fn new(
        file: Arc<dyn lsm::File>,
        form: Seal,
        runs: Vec<(u64, u64)>,
        identity: &str,
    ) -> Self {
        let reader = Reader::new(file, form, 0, 0);
        Self {
            reader,
            runs,
            identity: identity.to_owned(),
            whole: true,
            run: 0,
            from: 0,
            end: 0,
            rest: 0,
            open: false,
            damaged: Vec::new(),
        }
    }

    /// docs/spec/storage/outbox.md, Damaged
    pub fn next(&mut self) -> Result<Option<Keep>, StorageError> {
        self.next_as(&mut |payload, identity, whole| {
            let keep = Keep::decode(payload, identity, whole).ok()?;
            let size = match &keep {
                Keep::File { size, .. } => *size,
                Keep::Row { .. }
                | Keep::Pair { .. }
                | Keep::Keyring { .. }
                | Keep::Gone { .. }
                | Keep::Rejected { .. }
                | Keep::Retracted { .. }
                | Keep::Job { .. }
                | Keep::Framed { .. }
                | Keep::Pushed { .. } => 0,
            };
            Some((keep, size))
        })
    }

    /// docs/spec/storage/outbox.md, Damaged
    pub(super) fn next_as<T>(
        &mut self,
        read: &mut ReadItem<'_, T>,
    ) -> Result<Option<T>, StorageError> {
        self.done()?;
        loop {
            while self.reader.at() >= self.reader.limit {
                let Some(&(at, length)) = self.runs.get(self.run) else {
                    return Ok(None);
                };
                self.run += 1;
                self.reader.seek(at, at + length);
            }
            let at = self.reader.at();
            let Some(frame) = self.reader.frame()? else {
                if !self.reader.pass()? {
                    self.reader.end_run();
                }
                self.damaged.push((at, self.reader.at() - at));
                continue;
            };
            let Some((item, size)) = read(frame.payload(), &self.identity, self.whole) else {
                self.damaged.push((at, self.reader.at() - at));
                continue;
            };
            self.from = at;
            self.rest = size;
            self.open = true;
            return Ok(Some(item));
        }
    }

    pub fn chunk(&mut self) -> Result<Option<&[u8]>, StorageError> {
        if self.rest == 0 {
            return Ok(None);
        }
        let Some(frame) = self.reader.frame()? else {
            return Err(unreadable("a kept file's chunk is cut short"));
        };
        let payload = frame.payload();
        self.rest = self
            .rest
            .checked_sub(payload.len() as u64)
            .ok_or_else(|| unreadable("a kept file's chunks pass its size"))?;
        Ok(Some(payload))
    }

    pub fn done(&mut self) -> Result<(u64, u64), StorageError> {
        if self.open {
            while self.rest > 0 {
                let at = self.reader.at();
                if !self.reader.pass()? {
                    self.reader.end_run();
                    self.damaged.push((at, self.reader.at() - at));
                    self.rest = 0;
                    self.open = false;
                    self.end = at;
                    return Ok((self.from, at - self.from));
                }
                let around = AROUND as u64;
                self.rest = self.rest.saturating_sub(self.reader.at() - at - around);
            }
            self.open = false;
            self.end = self.reader.at();
        }
        Ok((self.from, self.end - self.from))
    }

    /// docs/spec/storage/outbox.md, Damaged
    pub fn abandon(&mut self) -> Result<(), StorageError> {
        let extent = self.done()?;
        self.damaged.push(extent);
        Ok(())
    }

    pub const fn damaged(&self) -> usize {
        self.damaged.len()
    }

    pub(crate) fn identity(&self) -> &str {
        &self.identity
    }

    pub(crate) const fn after(&self) -> At {
        At {
            run: self.run,
            offset: self.end,
            limit: self.reader.limit,
        }
    }

    pub(crate) const fn before(&self) -> At {
        At {
            run: self.run,
            offset: self.from,
            limit: self.reader.limit,
        }
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn reopened(&self, at: At) -> Self {
        let mut items = Self::new(
            Arc::clone(&self.reader.file),
            self.reader.form.clone(),
            self.runs.clone(),
            &self.identity,
        );
        items.run = at.run;
        items.reader.seek(at.offset, at.limit);
        items.from = at.offset;
        items.end = at.offset;
        items
    }
}

/// docs/spec/storage/outbox.md, Restored
#[derive(Clone, Copy, Default)]
pub(crate) struct At {
    run: usize,
    offset: u64,
    limit: u64,
}
