//! docs/spec/storage/lsm.yaml, Pooled

use std::sync::{Arc, Mutex, PoisonError};

use crate::frame::{length, take};
use crate::{Error, File, Io};

const HEADER: u64 = 4096;
const MAGIC: u32 = 0x324c_4f50;

pub struct PoolIo {
    slots: Vec<Arc<dyn File>>,
    names: Mutex<Vec<Option<String>>>,
}

struct PoolFile {
    slot: Arc<dyn File>,
}

impl PoolIo {
    /// docs/spec/storage/lsm.yaml, Pooled
    pub fn open(slots: Vec<Arc<dyn File>>) -> Result<Self, Error> {
        let names = slots
            .iter()
            .map(|slot| {
                let mut header = vec![0; usize::try_from(HEADER).unwrap_or(4096)];
                let read = slot.read(0, &mut header)?;
                let header = &header[..read];
                // docs/spec/storage/lsm.yaml, Pooled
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
                Self::named(header)
            })
            .collect::<Result<Vec<_>, Error>>()?;
        let mut held: Vec<&str> = names.iter().flatten().map(String::as_str).collect();
        held.sort_unstable();
        if let Some(twice) = held
            .array_windows()
            .find_map(|&[a, b]| (a == b).then_some(a))
        {
            return Err(Error::corrupt(
                "pool slot",
                format!("two slots name {twice}"),
            ));
        }
        Ok(Self {
            slots,
            names: Mutex::new(names),
        })
    }

    /// docs/spec/storage/lsm.yaml, Pooled
    fn header(name: &str) -> Vec<u8> {
        let mut header = MAGIC.to_le_bytes().to_vec();
        header.extend_from_slice(&length(name.len()).to_le_bytes());
        header.extend_from_slice(name.as_bytes());
        let checksum = crate::checksum::of(&header);
        header.extend_from_slice(&checksum.to_le_bytes());
        header
    }

    fn named(header: &[u8]) -> Result<Option<String>, Error> {
        let Some((name, end, checksum)) = Self::framed(header) else {
            return Ok(None);
        };
        if header.get(..end).map(crate::checksum::of) != Some(checksum) {
            return Ok(None);
        }
        String::from_utf8(name.to_vec())
            .map(Some)
            .map_err(|_| Error::corrupt("pool slot", "its whole header names no UTF-8 name"))
    }

    fn framed(header: &[u8]) -> Option<(&[u8], usize, u32)> {
        let magic = u32::from_le_bytes(*header.first_chunk()?);
        if magic != MAGIC {
            return None;
        }
        let (name, rest) = take(header.get(4..)?).ok()?;
        let end = header.subslice_range(rest)?.start;
        Some((name, end, u32::from_le_bytes(*rest.first_chunk()?)))
    }
}

impl PoolIo {
    /// docs/spec/storage/lsm.yaml, Pooled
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
            let file = &self.slots[free];
            file.truncate(0)?;
            file.write(0, &Self::header(name))?;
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

    fn start(&self, at: u64, len: u64) -> Result<(), Error> {
        self.slot.start(at + HEADER, len)
    }

    fn size(&self) -> Result<u64, Error> {
        Ok(self.slot.size()?.saturating_sub(HEADER))
    }

    fn truncate(&self, size: u64) -> Result<(), Error> {
        self.slot.truncate(size + HEADER)
    }
}
