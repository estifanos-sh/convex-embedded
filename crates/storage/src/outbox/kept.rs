//! docs/spec/storage/outbox.md, Kept

use super::Outbox;
use super::Pinned;
use super::Shelf;
use super::Stash;
use super::Still;
use super::file::HEAD;
use super::file::Place;
use super::file::RESERVE;
use super::file::Reader;
use super::file::Writer;
use super::index::Latest;
use super::io;
use super::item::Filed;
use super::item::ItemRecord;
use super::item::Keep;
#[cfg(feature = "counters")]
use super::item::created;
use super::item::rebound;
use super::items::Items;
use super::oversized;
use super::record::Kept;
use super::record::Run;
use super::record::copy;
use super::record::extend;
use super::record::sorted;
use super::record::subtract;
use super::rename::rename;
use crate::error::StorageError;
use rustc_hash::FxHashMap;
use std::collections::BTreeMap;
use std::sync::Arc;
#[cfg(feature = "counters")]
use value::Object;
use value::Value;

impl Outbox {
    pub const fn kept(file: usize) -> u8 {
        if file == 0 { 0 } else { 1 }
    }

    pub(crate) const fn naming(&self) -> bool {
        self.naming.is_some()
    }

    #[cfg(feature = "counters")]
    pub(crate) const fn naming_restored(&self) -> usize {
        self.named
    }

    /// docs/spec/storage/outbox.md, Damaged
    pub(super) fn rewritten(
        mut items: Items,
        bound: &FxHashMap<String, String>,
        writer: &mut Writer<'_>,
        runs: &mut Vec<Run>,
    ) -> Result<bool, StorageError> {
        let identity = items.identity.clone();
        let from = writer.end();
        let mut files = Vec::new();
        loop {
            let next = items.next_as(&mut |payload, identity, whole| {
                Some(match Keep::decode(payload, identity, whole).ok()? {
                    Keep::File { size, .. } => (None, size),
                    keep => (Some(rebound(keep, payload, identity, bound)?), 0),
                })
            });
            let Ok(next) = next else {
                writer.rewind(from);
                return Ok(false);
            };
            match next {
                None => break,
                Some(Some(item)) => {
                    writer.plain(&item)?;
                }
                Some(None) => {
                    let Ok((at, length)) = items.done() else {
                        writer.rewind(from);
                        return Ok(false);
                    };
                    extend(&mut files, &identity, at, length);
                }
            }
        }
        runs.append(&mut files);
        runs.extend(items.damaged.iter().map(|&(at, length)| Run {
            identity: identity.clone(),
            at,
            length,
        }));
        if writer.end() > from {
            runs.push(Run {
                identity,
                at: from,
                length: writer.end() - from,
            });
        }
        Ok(true)
    }

    pub fn kept_now(&self) -> &Kept {
        self.naming.as_ref().unwrap_or(&self.index.kept)
    }

    /// docs/spec/storage/outbox.md, Restored
    pub fn pin(&mut self) -> Pinned {
        self.abandon();
        if let Some(still) = self.still.upgrade() {
            return Pinned(still);
        }
        let still = Arc::new(Still);
        self.still = Arc::downgrade(&still);
        Pinned(still)
    }

    pub(super) fn still(&self) -> bool {
        self.still.strong_count() > 0
    }

    /// docs/spec/storage/outbox.md, Restored
    pub(crate) fn partitions(&mut self) -> Vec<String> {
        let mut partitions: Vec<String> = self
            .kept_now()
            .runs
            .iter()
            .map(|run| run.identity.clone())
            .collect();
        partitions.sort_unstable();
        partitions.dedup();
        partitions
    }

    pub fn items(&self, identity: &str) -> Option<Items> {
        let kept = self.kept_now();
        let runs: Vec<(u64, u64)> = kept
            .runs
            .iter()
            .filter(|run| run.identity == identity)
            .map(|run| (run.at, run.length))
            .collect();
        (!runs.is_empty()).then(|| {
            Items::new(
                Arc::clone(&self.shelves[kept.file]),
                self.shelf(kept.file),
                runs,
                identity,
            )
        })
    }

    /// docs/spec/storage/outbox.md, Restored
    pub fn latest(&self, identity: &str) -> Result<Latest, StorageError> {
        let mut latest = Latest::default();
        let Some(mut items) = self.items(identity) else {
            return Ok(latest);
        };
        items.whole = false;
        while let Some(keep) = items.next()? {
            if let Some((table, id)) = keep.key() {
                let key = (table.to_owned(), id.to_owned());
                latest.insert(key, items.done()?.0);
            }
        }
        Ok(latest)
    }

    /// docs/spec/storage/outbox.md, Renames
    pub fn rename(&self, identity: &str, value: &mut Value) {
        rename(value, self.index.bound(identity));
    }

    /// docs/spec/storage/outbox.md, Kept
    pub fn keep_begin(&mut self) -> Result<(), StorageError> {
        self.stash = Stash::Idle;
        self.abandon();
        if self.naming.is_some() {
            self.append(&[])?;
        }
        self.tidy()?;
        if self.index.kept.runs.is_empty() {
            for (file, shelf) in self.retire.iter_mut().enumerate() {
                if !self.index.kept.names(file) {
                    *shelf = Shelf::Retired;
                }
            }
        }
        if self.retiring() {
            self.sync()?;
        }
        let file = self.index.kept.file;
        self.retire[file] = Shelf::Live;
        self.stash = Stash::Written(Vec::new());
        Ok(())
    }

    #[cfg(feature = "counters")]
    pub fn keep_rows(
        &mut self,
        identity: &str,
        table: &str,
        rows: &[(String, Object)],
    ) -> Result<(), StorageError> {
        self.keep_items(
            identity,
            &mut rows.iter().map(|(id, value)| {
                let (at, fields) = created(value.clone());
                let mut item = ItemRecord::new(identity);
                item.row(table, id, at, &fields);
                item.finish()
            }),
        )
    }

    /// docs/spec/storage/outbox.md, Kept
    pub(crate) fn keep_pairs(
        &mut self,
        identity: &str,
        pairs: &[(String, String, String)],
    ) -> Result<(), StorageError> {
        self.keep_items(
            identity,
            &mut pairs.iter().map(|(table, id, to)| {
                let mut item = ItemRecord::new(identity);
                item.pair(table, id, to);
                item.finish()
            }),
        )
    }

    /// docs/spec/storage/outbox.md, Kept
    pub(crate) fn keep_keyrings(
        &mut self,
        identity: &str,
        roots: &BTreeMap<[u8; 32], Vec<Vec<u8>>>,
    ) -> Result<(), StorageError> {
        self.keep_items(
            identity,
            &mut roots.iter().map(|(root, entries)| {
                let mut item = ItemRecord::new(identity);
                item.keyring(root, entries);
                item.finish()
            }),
        )
    }

    /// docs/spec/storage/outbox.md, Kept
    fn keep_items(
        &mut self,
        identity: &str,
        items: &mut dyn Iterator<Item = Vec<u8>>,
    ) -> Result<(), StorageError> {
        let (file, mut writer) = self.kept_writer();
        let from = writer.end();
        for item in items {
            writer.plain(&item)?;
        }
        writer.flush()?;
        let end = writer.end();
        self.filled[file] = end;
        self.stashed(identity, from, end - from);
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Kept
    fn kept_writer(&self) -> (usize, Writer<'_>) {
        let file = self.index.kept.file;
        let writer = Writer::new(
            self.shelves[file].as_ref(),
            self.filled[file],
            self.sealing(Place::Kept(Self::kept(file))),
        );
        (file, writer)
    }

    /// docs/spec/storage/outbox.md, Items, Kept
    pub fn keep_file(
        &mut self,
        identity: &str,
        file: &Filed<'_>,
        chunks: &mut dyn FnMut(&mut Vec<u8>) -> Result<bool, StorageError>,
    ) -> Result<(), StorageError> {
        let (into, mut writer) = self.kept_writer();
        let mut item = ItemRecord::new(identity);
        item.file(file);
        let (from, _) = writer.plain(&item.finish())?;
        let mut chunk = std::mem::take(&mut writer.pieces.buffer);
        let mut size = 0;
        loop {
            let lead = chunk.len();
            chunk.resize(lead + HEAD, 0);
            let more = chunks(&mut chunk)?;
            if more && chunk.len() > lead + HEAD {
                let length = chunk.len() - lead - HEAD;
                size += length as u64;
                let at = writer.end() + lead as u64;
                let cipher = writer.sealing.cipher.as_ref();
                let nonce = cipher.nonce();
                let (head, payload) = chunk[lead..].split_at_mut(HEAD);
                head[..4].copy_from_slice(
                    &u32::try_from(length)
                        .map_err(|_| oversized())?
                        .to_be_bytes(),
                );
                head[4..].copy_from_slice(&nonce);
                let tag = cipher.seal(&writer.sealing.data(at), &nonce, payload);
                chunk.extend_from_slice(&tag);
            } else {
                chunk.truncate(lead);
            }
            writer.write(&chunk)?;
            chunk.clear();
            if !more {
                break;
            }
        }
        if size != file.size {
            return Err(StorageError::corrupt(
                "a kept file",
                "its bytes are not its size".to_owned(),
            ));
        }
        let end = writer.end();
        self.filled[into] = end;
        self.stashed(identity, from, end - from);
        Ok(())
    }

    /// docs/spec/storage/outbox.md, Kept
    pub fn keep_end(&mut self) -> Result<(), StorageError> {
        let mut runs = match std::mem::replace(&mut self.stash, Stash::Idle) {
            Stash::Written(runs) if !runs.is_empty() => runs,
            Stash::Idle | Stash::Written(_) | Stash::Ended { .. } => return Ok(()),
        };
        let file = self.index.kept.file;
        self.shelves[file].order().map_err(io)?;
        self.abandon();
        let before = self.index.kept.clone();
        let mut kept = before.clone();
        kept.runs.append(&mut runs);
        sorted(&mut kept.runs);
        self.naming = Some(kept);
        if let Err(error) = self.append(&[]) {
            self.naming = None;
            return Err(error);
        }
        self.stash = Stash::Ended { before };
        Ok(())
    }

    fn stashed(&mut self, identity: &str, at: u64, length: u64) {
        match &mut self.stash {
            Stash::Written(runs) => extend(runs, identity, at, length),
            Stash::Idle | Stash::Ended { .. } => {
                let mut runs = Vec::new();
                extend(&mut runs, identity, at, length);
                self.stash = Stash::Written(runs);
            }
        }
    }

    /// docs/spec/storage/outbox.md, Kept
    pub fn unkeep(&mut self) -> bool {
        match std::mem::replace(&mut self.stash, Stash::Idle) {
            Stash::Ended { before } => {
                self.abandon();
                self.naming = Some(before);
                true
            }
            Stash::Idle | Stash::Written(_) => false,
        }
    }

    /// docs/spec/storage/outbox.md, Restored
    pub fn shelve(&mut self, _pinned: &Pinned, identity: &str, restored: &[(u64, u64)]) {
        self.abandon();
        let kept = self.kept_now().clone();
        let mut restored = restored.to_vec();
        restored.sort_unstable();
        let mut runs = Vec::with_capacity(kept.runs.len());
        for run in kept.runs {
            if run.identity == identity {
                subtract(run, &restored, &mut runs);
            } else {
                runs.push(run);
            }
        }
        self.named += restored.len();
        self.naming = Some(Kept {
            file: kept.file,
            runs,
        });
    }

    /// docs/spec/storage/outbox.md, Compact
    pub(super) fn reclaim(&mut self, kept: Kept) -> (Kept, Option<usize>) {
        let live: u64 = kept.runs.iter().map(|run| run.length).sum();
        let from = kept.file;
        if self.other.left()
            || self.still()
            || self.copied.names(1 - from)
            || self.behind.names(1 - from)
            || self.filled[from].saturating_sub(live) < live.max(RESERVE as u64)
        {
            return (kept, None);
        }
        if let Ok(moved) = self.move_runs(&kept) {
            (moved, Some(from))
        } else {
            self.retire[1 - from] = Shelf::Retired;
            (kept, None)
        }
    }

    /// docs/spec/storage/outbox.md, Frame, Damaged
    pub fn move_runs(&mut self, kept: &Kept) -> Result<Kept, StorageError> {
        let from = kept.file;
        let to = 1 - from;
        let mut runs = kept.runs.clone();
        sorted(&mut runs);
        let (source, target) = (
            Arc::clone(&self.shelves[from]),
            Arc::clone(&self.shelves[to]),
        );
        target.truncate(0).map_err(io)?;
        self.retire[to] = Shelf::Live;
        self.filled[to] = 0;
        let mut reader = Reader::new(Arc::clone(&source), self.shelf(from), 0, 0);
        let into = Self::kept(to);
        let mut writer = Writer::new(target.as_ref(), 0, self.sealing(Place::Kept(into)));
        let mut piece = Vec::new();
        let mut moved = Vec::with_capacity(runs.len());
        for partition in runs.chunk_by(|one, two| one.identity == two.identity) {
            copy(
                &mut reader,
                source.as_ref(),
                partition,
                &mut writer,
                into,
                &mut piece,
                &mut moved,
            )??;
        }
        writer.flush()?;
        target.order().map_err(io)?;
        self.filled[to] = writer.end();
        Ok(Kept {
            file: to,
            runs: moved,
        })
    }
}

/// docs/spec/storage/outbox.md, Damaged
#[derive(Default)]
pub struct Restored {
    pub written: usize,
    pub damaged: usize,
    /// docs/spec/storage/outbox.md, Restored
    pub cut: Vec<crate::store::outbox::CutFrames>,
}

impl Restored {
    /// docs/spec/storage/outbox.md, Damaged
    #[cold]
    #[optimize(size)]
    #[inline(never)]
    #[must_use]
    pub fn report(&self) -> String {
        format!(
            "{} kept items cannot be read; they were preserved",
            self.damaged
        )
    }
}
