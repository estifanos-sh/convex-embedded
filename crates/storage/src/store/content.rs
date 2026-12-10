//! A file's bytes: streamed into a stage as arena records ([`crate::arena`]), named by one
//! small commit that publishes them, held per generation and partition until the last hold lets
//! go of them, and copied out of a sealed arena by cleaning's bounded steps.

use rustc_hash::FxHashMap;

use super::{StorageError, Txn};
use crate::arena::{Arenas, CHUNK, Phase, Relocation, Runs};
use crate::keyspace::content::{Body, Content, Tally};

/// A content a write is streaming in: the hash and size of the pieces so far, the arena its
/// records go to and where they lie, and the bytes of the chunk not yet whole. It lives in the
/// store instance that opened it; an instance that ends leaves its records dead in their arena.
pub(super) struct Stage {
    hash: value::Hasher,
    size: u64,
    arena: u8,
    runs: Runs,
    tail: Vec<u8>,
}

/// The stages this instance holds, by the handle each was opened under.
#[derive(Default)]
pub(super) struct Stages {
    next: u64,
    open: FxHashMap<u64, Stage>,
}

impl Txn<'_> {
    /// The bytes a file chunk holds, but a content's last.
    pub(crate) const fn chunk_bytes() -> usize {
        CHUNK
    }

    /// Opens a stage in the active arena; answers its handle. Nothing is written until a chunk
    /// is whole.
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

    /// Appends `piece` to the stage `handle`: each chunk it completes is appended to the stage's
    /// arena as one record, from the piece itself when the stage holds no partial chunk.
    pub(crate) fn stage_append(&self, handle: u64, mut piece: &[u8]) -> Result<(), StorageError> {
        let arenas = self.driver.arenas();
        let mut stages = self.store().stages.lock();
        let stage = stages.open.get_mut(&handle).ok_or(StorageError::Ended)?;
        stage.hash.fixed(piece);
        stage.size += piece.len() as u64;
        while !piece.is_empty() {
            if stage.tail.is_empty() && piece.len() >= CHUNK {
                let (whole, rest) = piece.split_at(CHUNK);
                let at = arenas
                    .append(stage.arena, whole)
                    .map_err(|error| self.driver.failed(error))?;
                stage.runs.push(at);
                piece = rest;
                continue;
            }
            let taken = (CHUNK - stage.tail.len()).min(piece.len());
            stage.tail.extend_from_slice(&piece[..taken]);
            piece = &piece[taken..];
            if stage.tail.len() == CHUNK {
                let at = arenas
                    .append(stage.arena, &stage.tail)
                    .map_err(|error| self.driver.failed(error))?;
                stage.runs.push(at);
                stage.tail.clear();
            }
        }
        Ok(())
    }

    /// Drops the stage `handle`, whose records are dead from now on. A stage this instance does
    /// not hold is already gone.
    pub(crate) fn stage_discard(&self, handle: u64) {
        let mut stages = self.store().stages.lock();
        if stages.open.remove(&handle).is_some() {
            self.driver.arenas().cleaning.lock().check = true;
        }
    }

    /// The digest and size of what the stage `handle` holds so far, which a caller checks against
    /// what it expects before it publishes.
    pub(crate) fn stage_digest(&self, handle: u64) -> Result<([u8; 32], u64), StorageError> {
        let stages = self.store().stages.lock();
        let stage = stages.open.get(&handle).ok_or(StorageError::Ended)?;
        Ok((stage.hash.clone().finish(), stage.size))
    }

    /// Publishes the stage `handle` inside the caller's commit: its last chunk appended, its
    /// records ordered before the commit, and a content minted to name them by their digest, or,
    /// when another content already holds the same bytes, its records left dead for that one.
    /// Answers the digest and size. The instance keeps the stage until the caller's commit lands
    /// and it calls [`Self::stage_forget`], so a commit that fails leaves it for a discard.
    pub(crate) fn stage_publish(&self, handle: u64) -> Result<([u8; 32], u64), StorageError> {
        let arenas = self.driver.arenas();
        let mut stages = self.store().stages.lock();
        let stage = stages.open.get_mut(&handle).ok_or(StorageError::Ended)?;
        if !stage.tail.is_empty() {
            let at = arenas
                .append(stage.arena, &stage.tail)
                .map_err(|error| self.driver.failed(error))?;
            stage.runs.push(at);
            stage.tail = Vec::new();
        }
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

    /// Lets go of a stage whose publish committed.
    pub(crate) fn stage_forget(&self, handle: u64) {
        self.store().stages.lock().open.remove(&handle);
    }

    /// Holds the bytes `sha256` names for `storage_id` of `generation`'s partition `identity`;
    /// a hold already there is kept.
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
        match held {
            Some(held) if held == *sha256 => return Ok(()),
            Some(_) => self.file_release(generation, identity, storage_id)?,
            None => {}
        }
        self.driver.keys(&mut |keys| {
            let mut content = keys.content_read(sha256)?.ok_or_else(|| {
                StorageError::Invariant("a file holds bytes the store does not".to_owned())
            })?;
            content.holders += 1;
            keys.content_write(sha256, content);
            keys.hold_write(generation, identity, storage_id, sha256)?;
            Ok(())
        })
    }

    /// Lets go of what `storage_id` of `generation`'s partition `identity` holds; the last hold
    /// on some bytes drops them, one range deletion whatever their size.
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

    /// Holds `storage_id`'s bytes in the active generation and partition.
    pub(crate) fn file_hold_here(
        &self,
        storage_id: &str,
        sha256: &[u8; 32],
    ) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.file_hold(self.driver.generation(), &identity, storage_id, sha256)
    }

    /// Releases `storage_id`'s bytes in the active generation and partition.
    pub(crate) fn file_release_here(&self, storage_id: &str) -> Result<(), StorageError> {
        let identity = self.identity_key.read();
        self.file_release(self.driver.generation(), &identity, storage_id)
    }

    /// Releases every hold of `generation`, a step's bytes of them at a time; answers how many
    /// it released and whether any remain.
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

    /// Releases every hold `identity` has in every generation: a reset partition keeps no bytes.
    pub(crate) fn holds_release_identity(&self, identity: &str) -> Result<(), StorageError> {
        let budget = lsm::STEP;
        let generations = self.driver.keys(&mut |keys| keys.hold_generations())?;
        for generation in generations {
            let mut after: Option<String> = None;
            loop {
                let page = self.driver.keys(&mut |keys| {
                    let from = after.as_deref().map(|storage_id| (identity, storage_id));
                    keys.holds_page(generation, Some(identity), from, budget)
                })?;
                let Some((_, last)) = page.last() else {
                    break;
                };
                for (_, storage_id) in &page {
                    self.file_release(generation, identity, storage_id)?;
                }
                after = Some(last.clone());
            }
        }
        Ok(())
    }

    /// One bounded step of cleaning, of about `budget` bytes: answers the bytes it did and
    /// whether cleaning is still under way. Runs outside any transaction, as a store job.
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

    /// [`Self::arenas_step`] on the phase it took.
    fn clean(&self, phase: &mut Phase, budget: u64) -> Result<u64, StorageError> {
        let mut work = 0u64;
        loop {
            let tally = self.driver.keys(&mut |keys| keys.tally_read())?;
            let go = match phase {
                Phase::Sealed {
                    moving: Some(_), ..
                } => work < budget && self.clean_copy(phase, tally, &mut work)?,
                Phase::Sealed { moving: None, .. } => {
                    work < budget && self.clean_next(phase, tally, budget, &mut work)?
                }
                Phase::Rest => self.clean_look(phase, tally)?,
            };
            if !go {
                return Ok(work);
            }
        }
    }

    /// Copies the next record being moved into the active arena, or, once every one is, names
    /// the copies in place of the body they had, or hands them to their stage.
    fn clean_copy(
        &self,
        phase: &mut Phase,
        tally: Tally,
        work: &mut u64,
    ) -> Result<bool, StorageError> {
        let Phase::Sealed { after, moving } = phase else {
            return Ok(false);
        };
        let Some(Relocation {
            stage,
            content,
            body,
            runs,
        }) = moving
        else {
            return Ok(false);
        };
        let arenas = self.driver.arenas();
        let failed = |error| self.driver.failed(error);
        let copied = runs.count();
        if u64::from(copied) < body.size.div_ceil(CHUNK as u64) {
            let len = Arenas::chunk(body.size, copied);
            let at = body.runs.at(copied).ok_or_else(|| {
                StorageError::Invariant("a file body names fewer records than its size".to_owned())
            })?;
            let mut appended = None;
            arenas
                .read(body.arena, at, len, &mut |payload| {
                    appended = Some(arenas.append(tally.active, payload));
                })
                .map_err(failed)?;
            if let Some(appended) = appended {
                runs.push(appended.map_err(failed)?);
            }
            *work += len;
            return Ok(true);
        }
        if let Some(handle) = *stage {
            // A stage appending since its copy began has records past it to copy; one that ended
            // left its records dead, or published them as a content the scan comes to.
            let mut stages = self.store().stages.lock();
            if let Some(open) = stages
                .open
                .get_mut(&handle)
                .filter(|open| open.arena == body.arena)
            {
                if open.runs.count() > copied {
                    body.runs = open.runs.clone();
                    body.size = u64::from(open.runs.count()) * CHUNK as u64;
                    return Ok(true);
                }
                open.arena = tally.active;
                open.runs = std::mem::take(runs);
            }
            *moving = None;
            return Ok(true);
        }
        // The copies are ordered before the commit that names them; a body let go since the copy
        // began keeps what it holds, and its copies are dead.
        arenas.order(tally.active).map_err(failed)?;
        let bytes = Arenas::bytes(body.size);
        self.atomic(|| {
            self.driver.keys(&mut |keys| {
                if keys.body_read(*content)?.as_ref() != Some(&*body) {
                    return Ok(());
                }
                keys.body_write(
                    *content,
                    &Body {
                        arena: tally.active,
                        size: body.size,
                        runs: std::mem::take(runs),
                    },
                );
                let mut tally = keys.tally_read()?;
                let from = &mut tally.live[usize::from(body.arena)];
                *from = from.saturating_sub(bytes);
                tally.live[usize::from(tally.active)] += bytes;
                keys.tally_write(tally);
                Ok(())
            })
        })?;
        *after = *content;
        *moving = None;
        Ok(true)
    }

    /// Finds the next content the sealed arena holds, then the next stage still appending to it;
    /// once none is left, truncates the arena behind a fence that makes every copy and release
    /// naming its records durable.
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

    /// Weighs the active arena: once its dead bytes weigh as much as what its contents and open
    /// stages hold, all of which cleaning copies, seals it and makes the other active. A sealed arena
    /// that still holds bytes, as an open finds one whose cleaning a crash cut short, is cleaned
    /// first.
    fn clean_look(&self, phase: &mut Phase, tally: Tally) -> Result<bool, StorageError> {
        let arenas = self.driver.arenas();
        let (active, sealed) = (tally.active, 1 - tally.active);
        if arenas.end(sealed) == 0 {
            if !std::mem::take(&mut arenas.cleaning.lock().check) {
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
        }
        *phase = Phase::Sealed {
            after: 0,
            moving: None,
        };
        Ok(true)
    }
}
