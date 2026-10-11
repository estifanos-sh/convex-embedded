//! Named files over a fixed pool of raw files. A browser worker can open OPFS sync access handles
//! only asynchronously, so the worker opens the whole pool before the engine runs and the engine
//! names, creates, and deletes files inside it synchronously. A slot's header names the file it
//! holds: `[magic u32][name length u32][name]`, made durable by the file's own first sync. A
//! delete truncates the slot to nothing and syncs that; a retire truncates it alone. A slot whose
//! header is zeros or torn, even inside its magic, is free; one that starts with another format's
//! magic was written by something else, and the pool refuses to open over it.
//!
//! Neither a new file's header nor a retired file's truncation needs a sync of its own. The engine
//! syncs every file before a manifest names it, which makes its header and the truncation of
//! whatever the slot held before durable with it, and it retires only files no manifest names any
//! more. A crash before that sync leaves a slot that is free or names a file no manifest names, an
//! old one or the new one, and the next open deletes every such file, durably, before it creates
//! one. The engine deletes durably a name it may create again, so no two slots name one file.

use std::sync::{Arc, Mutex, PoisonError};

use crate::frame::{length, take};
use crate::{Error, File, Io};

const HEADER: u64 = 4096;
const MAGIC: u32 = 0x504f_4f4c;

pub struct PoolIo {
    slots: Vec<Arc<dyn File>>,
    names: Mutex<Vec<Option<String>>>,
}

struct PoolFile {
    slot: Arc<dyn File>,
}

impl PoolIo {
    /// The pool over `slots`, reading which file each slot holds.
    pub fn open(slots: Vec<Arc<dyn File>>) -> Result<Self, Error> {
        let names = slots
            .iter()
            .map(|slot| {
                let mut header = vec![0; usize::try_from(HEADER).unwrap_or(4096)];
                let read = slot.read(0, &mut header)?;
                let header = &header[..read];
                // A slot that starts with another format's magic belongs to something else, such
                // as another store's database, and the pool never takes it over. One whose header
                // is zeros or torn is free: its header never reached storage.
                let foreign = header
                    .iter()
                    .zip(MAGIC.to_le_bytes())
                    .any(|(&held, ours)| held != 0 && held != ours);
                if foreign {
                    return Err(Error::corrupt(
                        "pool slot",
                        "it holds a file this engine did not write",
                    ));
                }
                Ok(Self::named(header))
            })
            .collect::<Result<Vec<_>, Error>>()?;
        Ok(Self {
            slots,
            names: Mutex::new(names),
        })
    }

    fn named(header: &[u8]) -> Option<String> {
        let magic = u32::from_le_bytes(header.get(..4)?.try_into().ok()?);
        if magic != MAGIC {
            return None;
        }
        let (name, _) = take(&header[4..]).ok()?;
        String::from_utf8(name.to_vec()).ok()
    }
}

impl PoolIo {
    /// Truncates `name`'s slot to nothing and frees it, syncing the truncation when `durable`.
    fn free(&self, name: &str, durable: bool) -> Result<(), Error> {
        let mut names = self.names.lock().unwrap_or_else(PoisonError::into_inner);
        if let Some(slot) = names.iter().position(|held| held.as_deref() == Some(name)) {
            let file = &self.slots[slot];
            file.truncate(0)?;
            if durable {
                file.order().map_err(|_| Error::Indeterminate)?;
            }
            names[slot] = None;
        }
        Ok(())
    }
}

impl Io for PoolIo {
    fn open(&self, name: &str) -> Result<Arc<dyn File>, Error> {
        let mut names = self.names.lock().unwrap_or_else(PoisonError::into_inner);
        let slot = if let Some(slot) = names.iter().position(|held| held.as_deref() == Some(name)) {
            slot
        } else {
            let free = names
                .iter()
                .position(Option::is_none)
                .ok_or_else(|| Error::Io {
                    file: name.to_owned(),
                    detail: "the file pool is full".to_owned(),
                })?;
            let mut header = MAGIC.to_le_bytes().to_vec();
            header.extend_from_slice(&length(name.len()).to_le_bytes());
            header.extend_from_slice(name.as_bytes());
            let file = &self.slots[free];
            file.truncate(0)?;
            file.write(0, &header)?;
            names[free] = Some(name.to_owned());
            free
        };
        Ok(Arc::new(PoolFile {
            slot: Arc::clone(&self.slots[slot]),
        }))
    }

    fn delete(&self, name: &str) -> Result<(), Error> {
        self.free(name, true)
    }

    fn retire(&self, name: &str) -> Result<(), Error> {
        self.free(name, false)
    }

    fn has(&self, name: &str) -> Result<bool, Error> {
        let names = self.names.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(names.iter().any(|held| held.as_deref() == Some(name)))
    }

    fn names(&self) -> Result<Vec<String>, Error> {
        let names = self.names.lock().unwrap_or_else(PoisonError::into_inner);
        Ok(names.iter().flatten().cloned().collect())
    }

    fn capacity(&self) -> Option<usize> {
        Some(self.slots.len())
    }
}

impl File for PoolFile {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, Error> {
        self.slot.read(at + HEADER, buffer)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), Error> {
        self.slot.write(at + HEADER, bytes)
    }

    fn sync(&self) -> Result<(), Error> {
        self.slot.sync()
    }

    fn order(&self) -> Result<(), Error> {
        self.slot.order()
    }

    fn size(&self) -> Result<u64, Error> {
        Ok(self.slot.size()?.saturating_sub(HEADER))
    }

    fn truncate(&self, size: u64) -> Result<(), Error> {
        self.slot.truncate(size + HEADER)
    }
}
