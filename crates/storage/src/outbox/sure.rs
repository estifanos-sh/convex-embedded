//! docs/spec/storage/outbox.md, Rewritten

use super::probe::Unreadable;
use crate::guarded::Guarded;
use std::sync::Arc;

/// docs/spec/storage/outbox.md, Rewritten
pub(super) struct Sure {
    file: Arc<dyn lsm::File>,
    sound: Guarded<Result<(), lsm::Error>>,
    unread: Unreadable,
}

impl Sure {
    pub(super) fn new(file: Arc<dyn lsm::File>, unread: Unreadable) -> Self {
        Self {
            file,
            sound: Guarded::new(Ok(())),
            unread,
        }
    }
}

impl lsm::File for Sure {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, lsm::Error> {
        self.unread.read(self.file.as_ref(), at, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), lsm::Error> {
        self.file.write(at, bytes)
    }

    /// docs/spec/storage/outbox.md, Rewritten
    fn sync(&self) -> Result<(), lsm::Error> {
        let mut sound = self.sound.lock();
        *sound = sound.clone().and_then(|()| self.file.sync());
        sound.clone()
    }

    /// docs/spec/storage/outbox.md, Rewritten
    fn order(&self) -> Result<(), lsm::Error> {
        let mut sound = self.sound.lock();
        *sound = sound.clone().and_then(|()| self.file.order());
        sound.clone()
    }

    fn start(&self, at: u64, len: u64) -> Result<(), lsm::Error> {
        self.file.start(at, len)
    }

    fn size(&self) -> Result<u64, lsm::Error> {
        self.file.size()
    }

    fn truncate(&self, size: u64) -> Result<(), lsm::Error> {
        self.file.truncate(size)
    }
}
