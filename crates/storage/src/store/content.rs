//! docs/spec/storage/layout.md, `FileStore`

use rustc_hash::FxHashMap;

use super::{StorageError, Txn};
use crate::arena::{Arenas, CHUNK, Phase, Relocation, Runs};
use crate::keyspace::assets::OwnFile;
use crate::keyspace::content::{Body, Content, Tally};

pub(super) struct Stage {
    hash: value::Hasher,
    size: u64,
    arena: u8,
    runs: Runs,
    tail: Vec<u8>,
}

#[derive(Default)]
pub(super) struct Stages {
    next: u64,
    open: FxHashMap<u64, Stage>,
}

impl Stage {
    fn record(&mut self, arenas: &Arenas, chunk: &[u8]) -> Result<(), lsm::Error> {
        self.runs.push(arenas.append(self.arena, chunk)?);
        Ok(())
    }

    fn append(&mut self, arenas: &Arenas, piece: &[u8]) -> Result<(), lsm::Error> {
        let open = (CHUNK - self.tail.len()) % CHUNK;
        let (topped, rest) = piece.split_at(open.min(piece.len()));
        self.tail.extend_from_slice(topped);
        if self.tail.len() == CHUNK {
            self.flush(arenas)?;
        }
        let (whole, part) = rest.as_chunks::<CHUNK>();
        for chunk in whole {
            self.record(arenas, chunk)?;
        }
        self.tail.extend_from_slice(part);
        Ok(())
    }

    fn flush(&mut self, arenas: &Arenas) -> Result<(), lsm::Error> {
        if !self.tail.is_empty() {
            self.runs.push(arenas.append(self.arena, &self.tail)?);
            self.tail.clear();
        }
        Ok(())
    }
}

impl Txn<'_> {
    /// docs/spec/files/storage.yaml, Transfer
    pub(crate) fn stage_open(&self) -> Result<u64, StorageError> {
        let arena = self.driver.keys(&mut |keys| keys.tally_read())?.active;
        let mut stages = self.store().stages.lock();
        stages.next += 1;
        let handle = stages.next;
        stages.open.insert(
            handle,
            Stage {
                hash: value::Hasher::new(value::Domain::FILE),
                size: 0,
                arena,
                runs: Runs::default(),
                tail: Vec::new(),
            },
        );
        Ok(handle)
    }

    pub(crate) fn stage_append(&self, handle: u64, piece: &[u8]) -> Result<(), StorageError> {
        let mut stages = self.store().stages.lock();
        let stage = stages.open.get_mut(&handle).ok_or(StorageError::Ended)?;
        stage.hash.fixed(piece);
        stage.size += piece.len() as u64;
        stage
            .append(self.driver.arenas(), piece)
            .map_err(|error| self.driver.failed(error))
    }

    pub(crate) fn stage_discard(&self, handle: u64) {
        let mut stages = self.store().stages.lock();
        if stages.open.remove(&handle).is_some() {
            self.driver.arenas().cleaning.lock().check = true;
        }
    }

    pub(crate) fn stage_digest(&self, handle: u64) -> Result<([u8; 32], u64), StorageError> {
        let stages = self.store().stages.lock();
        let stage = stages.open.get(&handle).ok_or(StorageError::Ended)?;
        Ok((stage.hash.clone().finish(), stage.size))
    }

    pub(crate) fn stage_publish(&self, handle: u64) -> Result<([u8; 32], u64), StorageError> {
        let arenas = self.driver.arenas();
        let mut stages = self.store().stages.lock();
        let stage = stages.open.get_mut(&handle).ok_or(StorageError::Ended)?;
        stage
            .flush(arenas)
            .map_err(|error| self.driver.failed(error))?;
        stage.tail = Vec::new();
        let sha256 = stage.hash.clone().finish();
        let (size, arena) = (stage.size, stage.arena);
        let fresh = self.driver.keys(&mut |keys| {
            if keys.content_read(&sha256)?.is_some() {
                return Ok(false);
            }
            let id = keys.content_mint()?;
            keys.body_write(
                id,
                &Body {
                    arena,
                    size,
                    runs: std::mem::take(&mut stage.runs),
                },
            );
            keys.content_write(
                &sha256,
                Content {
                    id,
                    size,
                    holders: 0,
                },
            );
            let mut tally = keys.tally_read()?;
            tally.live[usize::from(arena)] += Arenas::bytes(size);
            keys.tally_write(tally);
            Ok(true)
        })?;
        if fresh {
            arenas
                .order(arena)
                .map_err(|error| self.driver.failed(error))?;
        } else {
            arenas.cleaning.lock().check = true;
        }
        Ok((sha256, size))
    }

    /// docs/spec/files/storage.yaml, Transfer
    pub(crate) fn stage_forget(&self, handle: u64) {
        self.store().stages.lock().open.remove(&handle);
    }

    pub(crate) fn file_hold(
        &self,
        generation: i64,
        identity: &str,
        storage_id: &str,
        sha256: &[u8; 32],
    ) -> Result<(), StorageError> {
        let held = self
            .driver
            .keys(&mut |keys| keys.hold_read(generation, identity, storage_id))?;
        if held == Some(*sha256) {
            return Ok(());
        }
        self.file_release(generation, identity, storage_id)?;
        self.driver.keys(&mut |keys| {
            let mut content = keys.content_read(sha256)?.ok_or_else(|| {
                StorageError::corrupt(
                    "a file hold",
                    "a file holds bytes the store does not".to_owned(),
                )
            })?;
            content.holders += 1;
            keys.content_write(sha256, content);
            keys.hold_write(generation, identity, storage_id, sha256)?;
            Ok(())
        })
    }

    pub(crate) fn file_release(
        &self,
        generation: i64,
        identity: &str,
        storage_id: &str,
    ) -> Result<(), StorageError> {
        self.driver.keys(&mut |keys| {
            let Some(sha256) = keys.hold_read(generation, identity, storage_id)? else {
                return Ok(());
            };
            keys.hold_delete(generation, identity, storage_id)?;
            if let Some(mut content) = keys.content_read(&sha256)? {
                content.holders = content.holders.saturating_sub(1);
                if content.holders == 0 {
                    keys.content_delete(&sha256);
                    if let Some(body) = keys.body_read(content.id)? {
                        keys.body_delete(content.id);
                        let mut tally = keys.tally_read()?;
                        let live = &mut tally.live[usize::from(body.arena)];
                        *live = live.saturating_sub(Arenas::bytes(body.size));
                        keys.tally_write(tally);
                    }
                    self.driver.arenas().cleaning.lock().check = true;
                } else {
                    keys.content_write(&sha256, content);
                }
            }
            Ok(())
        })
    }

    pub(crate) fn file_hold_here(
        &self,
        storage_id: &str,
        sha256: &[u8; 32],
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.file_hold(self.driver.generation(), &identity, storage_id, sha256)
    }

    pub(crate) fn file_release_here(&self, storage_id: &str) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.file_release(self.driver.generation(), &identity, storage_id)
    }

    pub(crate) fn holds_release_step(
        &self,
        generation: i64,
    ) -> Result<(usize, bool), StorageError> {
        let budget = lsm::STEP;
        let page = self
            .driver
            .keys(&mut |keys| keys.holds_page(generation, None, None, budget))?;
        let count = page.len();
        for (identity, storage_id) in &page {
            self.file_release(generation, identity, storage_id)?;
        }
        if let Some((identity, storage_id)) = page.last() {
            self.driver
                .keys(&mut |keys| keys.holds_past(generation, identity, storage_id))?;
        }
        Ok((count, count > 0))
    }

    /// docs/spec/patterns.yaml, Own
    pub(crate) fn holds_release_identity(
        &self,
        identity: &str,
    ) -> Result<Vec<OwnFile>, StorageError> {
        let generations = self.driver.keys(&mut |keys| keys.hold_generations())?;
        let mut own = Vec::new();
        for generation in generations {
            let mut after: Option<String> = None;
            loop {
                let page = self.driver.keys(&mut |keys| {
                    let from = after.as_deref().map(|storage_id| (identity, storage_id));
                    keys.holds_page(generation, Some(identity), from, lsm::STEP)
                })?;
                let Some((_, last)) = page.last() else {
                    break;
                };
                for (_, storage_id) in &page {
                    let kept = self
                        .driver
                        .keys(&mut |keys| keys.file_own(identity, storage_id))?;
                    if kept.is_none() {
                        self.file_release(generation, identity, storage_id)?;
                    }
                    own.extend(kept);
                }
                after = Some(last.clone());
            }
        }
        Ok(own)
    }

    pub(crate) fn arenas_step(&self, budget: usize) -> Result<(usize, bool), StorageError> {
        let arenas = self.driver.arenas();
        let (mut phase, due) = {
            let mut cleaning = arenas.cleaning.lock();
            let Some(phase) = cleaning.take() else {
                return Err(StorageError::Invariant(
                    "a cleaning step ran beside another".to_owned(),
                ));
            };
            let due = cleaning.check || matches!(phase, Phase::Sealed { .. });
            (phase, due)
        };
        let stepped = if due {
            self.clean(&mut phase, budget as u64)
        } else {
            Ok(0)
        };
        let under_way = matches!(phase, Phase::Sealed { .. });
        arenas.cleaning.lock().ran(phase);
        stepped.map(|work| (usize::try_from(work).unwrap_or(usize::MAX), under_way))
    }

    fn clean(&self, phase: &mut Phase, budget: u64) -> Result<u64, StorageError> {
        let mut work = 0u64;
        loop {
            let tally = self.driver.keys(&mut |keys| keys.tally_read())?;
            let go = match phase {
                Phase::Sealed { .. } if work >= budget => false,
                Phase::Sealed {
                    after,
                    moving: Some(moving),
                } => {
                    if self.clean_copy(after, moving, tally.active, &mut work)? {
                        *phase = Phase::Sealed {
                            after: *after,
                            moving: None,
                        };
                    }
                    true
                }
                Phase::Sealed { moving: None, .. } => {
                    self.clean_next(phase, tally, budget, &mut work)?
                }
                Phase::Rest => self.clean_look(phase, tally)?,
            };
            if !go {
                return Ok(work);
            }
        }
    }

    /// docs/spec/storage/arenas.md, Stages
    fn clean_copy(
        &self,
        after: &mut u64,
        moving: &mut Relocation,
        active: u8,
        work: &mut u64,
    ) -> Result<bool, StorageError> {
        let Relocation {
            stage,
            content,
            body,
            runs,
        } = moving;
        let arenas = self.driver.arenas();
        let failed = |error| self.driver.failed(error);
        let copied = runs.count();
        if let Some(at) = body.runs.at(copied) {
            let len = Arenas::chunk(body.size, copied);
            let mut appended = None;
            arenas
                .read(body.arena, at, len, &mut |payload| {
                    appended = Some(arenas.append(active, payload));
                })
                .map_err(failed)?;
            if let Some(appended) = appended {
                runs.push(appended.map_err(failed)?);
            }
            *work += len;
            return Ok(false);
        }
        if let Some(handle) = *stage {
            let mut stages = self.store().stages.lock();
            if let Some(open) = stages
                .open
                .get_mut(&handle)
                .filter(|open| open.arena == body.arena)
            {
                if open.runs.count() > copied {
                    body.runs = open.runs.clone();
                    body.size = u64::from(open.runs.count()) * CHUNK as u64;
                    return Ok(false);
                }
                open.arena = active;
                open.runs = std::mem::take(runs);
            }
            return Ok(true);
        }
        arenas.order(active).map_err(failed)?;
        let bytes = Arenas::bytes(body.size);
        let copy = Body {
            arena: active,
            size: body.size,
            runs: std::mem::take(runs),
        };
        let named = self.atomic(|| {
            self.driver.keys(&mut |keys| {
                if keys.body_read(*content)?.as_ref() != Some(&*body) {
                    return Ok(());
                }
                keys.body_write(*content, &copy);
                let mut tally = keys.tally_read()?;
                let from = &mut tally.live[usize::from(body.arena)];
                *from = from.saturating_sub(bytes);
                tally.live[usize::from(tally.active)] += bytes;
                keys.tally_write(tally);
                Ok(())
            })
        });
        // docs/spec/storage/end.md, Failed
        if let Err(error) = named {
            *runs = copy.runs;
            return Err(error);
        }
        *after = *content;
        Ok(true)
    }

    /// docs/spec/storage/arenas.md, Stages
    fn clean_next(
        &self,
        phase: &mut Phase,
        tally: Tally,
        budget: u64,
        work: &mut u64,
    ) -> Result<bool, StorageError> {
        let Phase::Sealed { after, moving } = &mut *phase else {
            return Ok(false);
        };
        let sealed = 1 - tally.active;
        let left = usize::try_from(budget - *work).unwrap_or(usize::MAX);
        let (last, found, more) = self
            .driver
            .keys(&mut |keys| keys.body_next(sealed, *after, left))?;
        *after = last;
        if let Some(body) = found {
            *moving = Some(Relocation {
                stage: None,
                content: last,
                body,
                runs: Runs::default(),
            });
            return Ok(true);
        }
        if more {
            *work = budget;
            return Ok(false);
        }
        let stages = self.store().stages.lock();
        if let Some((handle, open)) = stages.open.iter().find(|(_, open)| open.arena == sealed) {
            *moving = Some(Relocation {
                stage: Some(*handle),
                content: 0,
                body: Body {
                    arena: sealed,
                    size: u64::from(open.runs.count()) * CHUNK as u64,
                    runs: open.runs.clone(),
                },
                runs: Runs::default(),
            });
            return Ok(true);
        }
        drop(stages);
        let arenas = self.driver.arenas();
        let failed = |error| self.driver.failed(error);
        arenas.order(tally.active).map_err(failed)?;
        self.driver.fence(true)?;
        arenas.truncate(sealed).map_err(failed)?;
        *phase = Phase::Rest;
        Ok(false)
    }

    /// docs/spec/storage/arenas.md, Seal
    fn clean_look(&self, phase: &mut Phase, tally: Tally) -> Result<bool, StorageError> {
        let arenas = self.driver.arenas();
        let (active, sealed) = (tally.active, 1 - tally.active);
        if arenas.end(sealed) == 0 {
            if !arenas.cleaning.lock().check {
                return Ok(false);
            }
            let staged: u64 = self
                .store()
                .stages
                .lock()
                .open
                .values()
                .filter(|open| open.arena == active)
                .map(|open| Arenas::bytes(u64::from(open.runs.count()) * CHUNK as u64))
                .sum();
            let held = tally.live[usize::from(active)] + staged;
            let dead = arenas.end(active).saturating_sub(held);
            if dead == 0 || dead < held {
                arenas.cleaning.lock().check = false;
                return Ok(false);
            }
            self.atomic(|| {
                self.driver.keys(&mut |keys| {
                    keys.tally_write(Tally {
                        active: sealed,
                        ..tally
                    });
                    Ok(())
                })
            })?;
            arenas.cleaning.lock().check = false;
        }
        *phase = Phase::Sealed {
            after: 0,
            moving: None,
        };
        Ok(true)
    }
}
