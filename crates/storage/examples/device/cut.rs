//! A store's files in memory, as a power cut leaves them (AGENTS.md "Settlement and durability"):
//! each file's synced bytes plus any subset of its later writes. A `sync` makes every write before
//! it durable, as `F_FULLFSYNC` does; an `order` closes an epoch, so a cut keeps every write of the
//! epochs before the one it falls in, any subset of that epoch's and none after it. A `delete` is
//! durable at once; a `retire` is a write a cut may leave undone.

use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use lsm::{Error, File, Io};

use super::Random;

enum Op {
    Create(String),
    Write(String, u64, Vec<u8>),
    Truncate(String, u64),
    Retire(String),
}

#[derive(Default)]
struct State {
    files: BTreeMap<String, Vec<u8>>,
    durable: BTreeMap<String, Vec<u8>>,
    /// Every operation since the last sync, with the epoch it fell in.
    ops: Vec<(u64, Op)>,
    epoch: u64,
}

impl State {
    fn apply(files: &mut BTreeMap<String, Vec<u8>>, op: &Op) {
        match op {
            Op::Create(name) => {
                files.entry(name.clone()).or_default();
            }
            Op::Write(name, at, bytes) => {
                let file = files.entry(name.clone()).or_default();
                let at = usize::try_from(*at).unwrap_or(usize::MAX);
                if file.len() < at + bytes.len() {
                    file.resize(at + bytes.len(), 0);
                }
                file[at..at + bytes.len()].copy_from_slice(bytes);
            }
            Op::Truncate(name, size) => {
                if let Some(file) = files.get_mut(name) {
                    file.resize(usize::try_from(*size).unwrap_or(usize::MAX), 0);
                }
            }
            Op::Retire(name) => {
                files.remove(name);
            }
        }
    }
}

/// The files, shared by the store that writes them and the harness that cuts them.
#[derive(Clone, Default)]
pub(crate) struct Cut {
    state: Arc<Mutex<State>>,
}

impl Cut {
    fn lock(&self) -> MutexGuard<'_, State> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    /// The files a power cut now could leave: `kept` picks the epoch the cut falls in and which
    /// of its writes survive. `None` keeps only the synced bytes; every write survives with
    /// `Some(u64::MAX)` and no random draw.
    pub(crate) fn image(&self, cut: Option<u64>, random: &mut Random) -> Self {
        let state = self.lock();
        let mut files = state.durable.clone();
        if let Some(cut) = cut {
            for (epoch, op) in &state.ops {
                let kept = *epoch < cut || (*epoch == cut && random.below(2) == 0);
                if kept {
                    State::apply(&mut files, op);
                }
            }
        }
        Self {
            state: Arc::new(Mutex::new(State {
                durable: files.clone(),
                files,
                ops: Vec::new(),
                epoch: 0,
            })),
        }
    }

    /// The epochs a cut may fall in: from the first write since the last sync to the current.
    pub(crate) fn epochs(&self) -> (u64, u64) {
        let state = self.lock();
        let first = state.ops.first().map_or(state.epoch, |(epoch, _)| *epoch);
        (first, state.epoch)
    }

    /// Bytes every file holds.
    pub(crate) fn bytes(&self) -> usize {
        self.lock().files.values().map(Vec::len).sum()
    }
}

struct CutFile {
    name: String,
    cut: Cut,
}

impl Io for Cut {
    fn open(&self, name: &str) -> Result<Arc<dyn File>, Error> {
        let mut state = self.lock();
        if !state.files.contains_key(name) {
            state.files.insert(name.to_owned(), Vec::new());
            let epoch = state.epoch;
            state.ops.push((epoch, Op::Create(name.to_owned())));
        }
        Ok(Arc::new(CutFile {
            name: name.to_owned(),
            cut: self.clone(),
        }))
    }

    fn delete(&self, name: &str) -> Result<(), Error> {
        let mut state = self.lock();
        state.files.remove(name);
        state.durable.remove(name);
        state.ops.retain(|(_, op)| match op {
            Op::Create(held) | Op::Write(held, ..) | Op::Truncate(held, _) | Op::Retire(held) => {
                held != name
            }
        });
        Ok(())
    }

    fn retire(&self, name: &str) -> Result<(), Error> {
        let mut state = self.lock();
        state.files.remove(name);
        let epoch = state.epoch;
        state.ops.push((epoch, Op::Retire(name.to_owned())));
        Ok(())
    }

    fn has(&self, name: &str) -> Result<bool, Error> {
        Ok(self.lock().files.contains_key(name))
    }

    fn names(&self) -> Result<Vec<String>, Error> {
        Ok(self.lock().files.keys().cloned().collect())
    }
}

impl CutFile {
    fn missing(&self) -> Error {
        Error::Io {
            file: self.name.clone(),
            detail: "deleted".to_owned(),
        }
    }
}

impl File for CutFile {
    fn read(&self, at: u64, buffer: &mut [u8]) -> Result<usize, Error> {
        let state = self.cut.lock();
        let file = state.files.get(&self.name).ok_or_else(|| self.missing())?;
        let at = usize::try_from(at).unwrap_or(usize::MAX).min(file.len());
        let count = buffer.len().min(file.len() - at);
        buffer[..count].copy_from_slice(&file[at..at + count]);
        Ok(count)
    }

    fn write(&self, at: u64, bytes: &[u8]) -> Result<(), Error> {
        let mut state = self.cut.lock();
        if !state.files.contains_key(&self.name) {
            return Err(self.missing());
        }
        let op = Op::Write(self.name.clone(), at, bytes.to_vec());
        State::apply(&mut state.files, &op);
        let epoch = state.epoch;
        state.ops.push((epoch, op));
        Ok(())
    }

    fn sync(&self) -> Result<(), Error> {
        let mut state = self.cut.lock();
        state.durable = state.files.clone();
        state.ops.clear();
        state.epoch += 1;
        Ok(())
    }

    fn order(&self) -> Result<(), Error> {
        self.cut.lock().epoch += 1;
        Ok(())
    }

    fn size(&self) -> Result<u64, Error> {
        let state = self.cut.lock();
        let file = state.files.get(&self.name).ok_or_else(|| self.missing())?;
        Ok(file.len() as u64)
    }

    fn truncate(&self, size: u64) -> Result<(), Error> {
        let mut state = self.cut.lock();
        if !state.files.contains_key(&self.name) {
            return Err(self.missing());
        }
        let op = Op::Truncate(self.name.clone(), size);
        State::apply(&mut state.files, &op);
        let epoch = state.epoch;
        state.ops.push((epoch, op));
        Ok(())
    }
}
