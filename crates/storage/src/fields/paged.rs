use std::ops::{Bound, ControlFlow};
use std::sync::{Arc, OnceLock};

use rustc_hash::FxHashMap;
use sequence::v2::{Key, Nodes, OrderPage, Page, Position, Tree, ViewPage};
use sequence::{Id, ID};
use value::{Reader, Refusal, Writer as Bytes};

use super::prefix::Prefix;
use super::writes::Writes;
use crate::error::StorageError;
use crate::keyspace::Keys;

#[cold]
#[inline(never)]
fn missing(key: &Key) -> sequence::Error {
    sequence::Error::Store(format!("no page at {key:?}"))
}

#[cold]
#[inline(never)]
fn refused(refusal: &Refusal) -> sequence::Error {
    sequence::Error::Store(format!("a field's page: {refusal}"))
}

#[cold]
#[inline(never)]
fn failed(error: &StorageError) -> sequence::Error {
    sequence::Error::Store(error.to_string())
}

/// The bit an overlay's page versions carry: a canonical version never reaches it, so a key
/// names the generation its row sits under, and with it a version stays within the integers a
/// page spells exactly (2^53).
pub(crate) const OVERLAY: u64 = 1 << 52;

/// A field's pages as one operation reads and writes them: rows of `[FieldOrder]` and
/// `[FieldView]` under the field's generation, each at its page's key. What the operation writes
/// is readable at once and staged with its other writes. A row the trees stop reaching is listed
/// in `[FieldGone]` under the version that stopped it (its generation and key, the field's prefix
/// left to the reader), never deleted in the step that stopped it,
/// so the meta the store last committed reaches only stored rows; the next step deletes what the
/// steps before it listed (`reclaim`).
///
/// An overlay's pages (`Paged::overlay`) are the canonical version's it shares, read where that
/// version keeps them and never retired, and its own, under the overlay generation at versions
/// past `OVERLAY`: only the store's one overlay reaches those, so one it stops reaching is deleted
/// in the same step.
pub(crate) struct Paged<'a, 'k> {
    keys: &'a Keys<'k>,
    prefix: &'a Prefix,
    generation: u32,
    overlay: bool,
    version: u64,
    fresh: FxHashMap<Key, Arc<Fresh>>,
    gone: Vec<Key>,
    pub(crate) writes: Writes,
}

/// A page written in this operation, held as its bytes and decoded only if read back: a persist
/// of a list writes pages of its runs that the operation seldom reads again.
pub(crate) struct Fresh {
    bytes: Box<[u8]>,
    page: OnceLock<Arc<Page>>,
}

impl Fresh {
    fn page(&self, tree: Tree) -> Result<Arc<Page>, sequence::Error> {
        if let Some(page) = self.page.get() {
            return Ok(Arc::clone(page));
        }
        let page = decode(tree, &self.bytes)?;
        Ok(Arc::clone(self.page.get_or_init(|| page)))
    }
}

fn decode(tree: Tree, bytes: &[u8]) -> Result<Arc<Page>, sequence::Error> {
    Ok(Arc::new(match tree {
        Tree::Order => Page::Order(OrderPage::decode(bytes).map_err(|it| refused(&it))?),
        Tree::View | Tree::Marks | Tree::Directory | Tree::Starts => {
            Page::View(ViewPage::decode(bytes).map_err(|it| refused(&it))?)
        }
    }))
}

impl<'a, 'k> Paged<'a, 'k> {
    pub(crate) fn new(keys: &'a Keys<'k>, prefix: &'a Prefix, generation: u32) -> Self {
        Self {
            keys,
            prefix,
            generation,
            overlay: false,
            version: 0,
            fresh: FxHashMap::default(),
            gone: Vec::new(),
            writes: Writes::default(),
        }
    }

    /// The pages of the overlay drawn on canonical generation `generation`, its writes stamped
    /// `stamp` past `OVERLAY`.
    pub(crate) fn overlay(
        keys: &'a Keys<'k>,
        prefix: &'a Prefix,
        generation: u32,
        stamp: u64,
    ) -> Self {
        Self {
            overlay: true,
            version: OVERLAY | stamp,
            ..Self::new(keys, prefix, generation)
        }
    }

    /// The row page `key` sits in.
    fn row(&self, key: &Key) -> Result<Vec<u8>, sequence::Error> {
        if key.version & OVERLAY == 0 {
            self.prefix.page(self.generation, key)
        } else {
            self.prefix.page(Prefix::overlay(self.generation), key)
        }
        .map_err(Into::into)
    }

    /// The generations its lookups read, newest first: the overlay's own, then the canonical
    /// version's it shares.
    fn halves(&self) -> impl Iterator<Item = u32> {
        let own = self.overlay.then(|| Prefix::overlay(self.generation));
        own.into_iter().chain(std::iter::once(self.generation))
    }

    /// The generation its writes land under.
    const fn half(&self) -> u32 {
        if self.overlay {
            Prefix::overlay(self.generation)
        } else {
            self.generation
        }
    }

    /// The version every later write is stamped with.
    pub(crate) fn stamp(&mut self, version: u64) {
        self.version = version;
    }

    /// The bytes it has written: what a checkpoint costs.
    pub(crate) fn weight(&self) -> u64 {
        self.writes.weight()
    }

    /// Writes `page`, read from a snapshot, at its own key.
    pub(crate) fn put(&mut self, key: Key, page: Page) -> Result<(), sequence::Error> {
        let bytes = page.encode();
        self.keep(key, bytes, OnceLock::from(Arc::new(page)))
    }

    /// Writes `bytes` at `key`, readable at once.
    fn keep(
        &mut self,
        key: Key,
        bytes: Vec<u8>,
        page: OnceLock<Arc<Page>>,
    ) -> Result<(), sequence::Error> {
        let fresh = Fresh {
            bytes: bytes.as_slice().into(),
            page,
        };
        self.writes.put(self.row(&key)?, bytes);
        self.fresh.insert(key, Arc::new(fresh));
        Ok(())
    }

    /// The pages this persist wrote, which the operation's stores do not hold until it commits.
    pub(crate) fn written(&self) -> FxHashMap<Key, Arc<Fresh>> {
        self.fresh.clone()
    }

    /// Reads `pages`, another persist's of this operation, as its own.
    pub(crate) fn reading(&mut self, pages: &FxHashMap<Key, Arc<Fresh>>) {
        self.fresh.extend(
            pages
                .iter()
                .map(|(key, page)| (key.clone(), Arc::clone(page))),
        );
    }

    /// The rows this persist retired, which the next step deletes.
    pub(crate) fn retired(&self) -> &[Key] {
        &self.gone
    }

    /// Stages what an overlay's persist wrote and deleted.
    pub(crate) fn close(self, staged: &mut Writes) {
        self.writes.append(staged);
    }

    /// Delete every row the steps before this one listed, and the list, but those an older
    /// version still reaches: a row listed by a step past `retained` is read by the version a
    /// pending record's after-image stands on. Then list what this step retired.
    pub(crate) fn finish(
        mut self,
        staged: &mut Writes,
        retained: Option<u64>,
    ) -> Result<(), StorageError> {
        Self::reclaim(self.keys, self.prefix, staged, retained)?;
        for (at, key) in std::mem::take(&mut self.gone).iter().enumerate() {
            let mut row = Prefix::at(&self.prefix.gone, self.version);
            row.extend_from_slice(&u32::try_from(at).unwrap_or(u32::MAX).to_be_bytes());
            let mut out = Bytes::new();
            out.byte(0);
            out.u32(self.generation);
            key.write(&mut out);
            self.writes.put(row, out.finish());
        }
        self.writes.append(staged);
        Ok(())
    }

    /// The whole of generation `generation` is gone once the step that swapped past it commits.
    pub(crate) fn drop_generation(&mut self, generation: u32) {
        let mut runs = self.prefix.runs.clone();
        runs.extend_from_slice(&generation.to_be_bytes());
        let ranges = [
            self.prefix.pages(Tree::Order, generation),
            self.prefix.pages(Tree::View, generation),
            runs,
        ];
        for (at, lower) in ranges.into_iter().enumerate() {
            let mut row = Prefix::at(&self.prefix.gone, self.version);
            row.extend_from_slice(&(u32::MAX - u32::try_from(at).unwrap_or(0)).to_be_bytes());
            let mut out = Bytes::new();
            out.byte(1);
            out.bytes(&lower);
            out.bytes(&Prefix::end(&lower));
            self.writes.put(row, out.finish());
        }
    }

    /// The deletes of every row `[FieldGone]` lists at or below `retained` (every one when
    /// none), and of those lists.
    pub(crate) fn reclaim(
        keys: &Keys<'_>,
        prefix: &Prefix,
        staged: &mut Writes,
        retained: Option<u64>,
    ) -> Result<(), StorageError> {
        let end = match retained.and_then(|version| version.checked_add(1)) {
            Some(past) => Prefix::at(&prefix.gone, past),
            None => Prefix::end(&prefix.gone),
        };
        let mut listed = false;
        let mut failed = None;
        keys.visit(
            Bound::Included(prefix.gone.as_slice()),
            Bound::Excluded(end.as_slice()),
            lsm::Order::Asc,
            usize::MAX,
            &mut |_, bytes| {
                listed = true;
                let mut reader = Reader::new(bytes);
                let read = (|| -> Result<(), Refusal> {
                    if reader.tag(2)? == 0 {
                        let generation = reader.u32()?;
                        staged.delete(prefix.page(generation, &Key::read(&mut reader)?)?);
                    } else {
                        let lower = reader.bytes()?;
                        staged.range(lower, reader.bytes()?);
                    }
                    reader.finish()
                })();
                match read {
                    Ok(()) => ControlFlow::Continue(()),
                    Err(refusal) => {
                        failed = Some(StorageError::Decode {
                            expected: "a field's reclaim list",
                            index: 0,
                            got: refusal.to_string(),
                        });
                        ControlFlow::Break(())
                    }
                }
            },
        )?;
        if let Some(error) = failed {
            return Err(error);
        }
        if listed {
            staged.range(prefix.gone.clone(), end);
        }
        Ok(())
    }
}

impl Nodes for Paged<'_, '_> {
    fn read(&self, key: &Key) -> Result<Arc<Page>, sequence::Error> {
        if let Some(fresh) = self.fresh.get(key) {
            return fresh.page(key.position.tree);
        }
        let bytes = self
            .keys
            .read(&self.row(key)?)
            .map_err(|error| failed(&error))?
            .ok_or_else(|| missing(key))?;
        self.keys.pages.read(key.position.tree, bytes.len());
        decode(key.position.tree, &bytes)
    }

    fn write(&mut self, page: Page) -> Result<Key, sequence::Error> {
        let position = match &page {
            Page::Order(page) => page.position.clone(),
            Page::View(page) => page.position.clone(),
        };
        let key = Key {
            position,
            version: self.version,
        };
        self.keep(key.clone(), page.encode(), OnceLock::new())?;
        Ok(key)
    }

    fn file(
        &mut self,
        container: u32,
        (parent, leaf): (&Id, &Id),
        runs: &[(Id, u32)],
        changed: bool,
    ) -> Result<(), sequence::Error> {
        let base = self.prefix.runs(self.half(), container);
        // Each row and value is built at its exact size: the store keeps them as boxed slices,
        // which a buffer with room to spare is copied into again.
        let row = |id: &Id| {
            let id = id.bytes();
            let mut key = Vec::with_capacity(base.len() + id.len());
            key.extend_from_slice(&base);
            key.extend_from_slice(&id);
            key
        };
        let (leaf, parent) = (leaf.bytes(), parent.bytes());
        for (first, len) in runs {
            let last = first.add(len.saturating_sub(1));
            let mut out =
                Bytes::with_capacity(Bytes::width(last.clock) + leaf.len() + parent.len());
            out.u64(last.clock);
            out.raw(&leaf);
            out.raw(&parent);
            self.writes.put(row(first), out.finish());
            if changed && *len > 1 {
                self.writes.range(row(&first.add(1)), row(&last.add(1)));
            }
        }
        Ok(())
    }

    fn find(&self, container: u32, id: &Id) -> Result<Option<(Id, Id)>, sequence::Error> {
        for half in self.halves() {
            let base = self.prefix.runs(half, container);
            let mut lower = base.clone();
            lower.extend_from_slice(&id.writer.0);
            let mut upper = base;
            upper.extend_from_slice(&id.bytes());
            let mut found = None;
            self.keys
                .visit(
                    Bound::Included(lower.as_slice()),
                    Bound::Included(upper.as_slice()),
                    lsm::Order::Desc,
                    1,
                    &mut |_, bytes| {
                        let mut reader = Reader::new(bytes);
                        found = (|| -> Result<_, Refusal> {
                            let last = reader.u64()?;
                            let leaf = reader.array()?;
                            let parent = reader.array()?;
                            Ok((last, leaf, parent))
                        })()
                        .ok();
                        ControlFlow::Break(())
                    },
                )
                .map_err(|error| failed(&error))?;
            let filed = found.and_then(|(last, leaf, parent): (u64, [u8; ID], [u8; ID])| {
                Some((last, Id::decode(&leaf)?, Id::decode(&parent)?))
            });
            if let Some((_, leaf, parent)) = filed.filter(|(last, ..)| id.clock <= *last) {
                return Ok(Some((leaf, parent)));
            }
        }
        Ok(None)
    }

    fn latest(&self, position: &Position) -> Result<Option<Key>, sequence::Error> {
        for half in self.halves() {
            let lower = self.prefix.position(half, position)?;
            let upper = Prefix::end(&lower);
            let head = self.prefix.pages(position.tree, half).len();
            let mut found = None;
            self.keys
                .visit(
                    Bound::Included(lower.as_slice()),
                    Bound::Excluded(upper.as_slice()),
                    lsm::Order::Desc,
                    1,
                    &mut |row, _| {
                        let mut reader = Reader::new(row.get(head..).unwrap_or_default());
                        found = Key::read(&mut reader).ok();
                        ControlFlow::Break(())
                    },
                )
                .map_err(|error| failed(&error))?;
            if found.is_some() {
                return Ok(found);
            }
        }
        Ok(None)
    }

    fn retire(&mut self, key: &Key) -> Result<(), sequence::Error> {
        if self.overlay {
            if key.version & OVERLAY != 0 {
                self.fresh.remove(key);
                self.writes.delete(self.row(key)?);
            }
        } else if self.fresh.remove(key).is_some() {
            self.writes.delete(self.row(key)?);
        } else {
            self.gone.push(key.clone());
        }
        Ok(())
    }
}
