//! A collaborative field as the device holds it under hybrid H (arch/writers build5.md, lane 7):
//! the head the deployment last answered, in chunks of keyed chars under a router, and the
//! device's pending records over it, kept as the positions they were authored at until a call
//! mints their keys (wmint2.md C1, C2). The view is head ⊕ pending: the fold the deployment runs,
//! with each pending record's inserts placed in their gaps and its deletes hiding what they name,
//! so a record refused or folded leaves the view by its own overlay alone. Nothing in the product
//! reaches it yet.

mod call;
mod record;
mod view;

use std::collections::BTreeMap;
use std::rc::Rc;

use rustc_hash::FxHashSet;
use sequence::chunk::codec::Chunk;
use sequence::chunk::key::{resolve, El, Run, Who};
use sequence::chunk::map::{Map, Maps};
use sequence::chunk::op::Op;
use sequence::chunk::router::{Entry, Router};
use sequence::chunk::text::{Seg, Span, Text};

#[cfg(feature = "bench")]
pub use call::Controls;
pub use call::{Sweep, ROW_BOUND};
pub use record::{Anchor, Delete, Insert, Phase, Record, Target};
pub use view::{Cell, Count, Handle, Keyed, Piece, State, View};

use crate::error::StorageError;
use view::{engine, inc_of, lost};

/// Work a call did, counted: what the gates read in place of time.
#[derive(Clone, Copy, Debug, Default)]
pub struct Work {
    pub placed: u64,
    pub removed: u64,
    pub hidden: u64,
    pub translated: u64,
    pub rekeyed: u64,
}

pub struct Field {
    pub view: View,
    pub maps: Maps,
    /// The writer index the field's dictionary gave this device, once an answer named it.
    pub own: Option<u32>,
    /// The device's last record counter.
    pub counter: i64,
    /// The writer's key counter: the offset its next minted run starts at.
    pub offs: i64,
    pub records: BTreeMap<i64, Record>,
    pub work: Work,
    #[cfg(feature = "bench")]
    pub controls: Controls,
}

impl Field {
    /// The field as its seed: one incarnation holding the value at offsets `0..n` of run
    /// `[Inc(1)]`, which every device and the deployment build alike when no chunk is stored
    /// (build4.md §8).
    pub fn seed(value: &str) -> Result<Self, StorageError> {
        let run: Run = Rc::from([El::Inc(1)].as_slice());
        let segs = if value.is_empty() {
            Vec::new()
        } else {
            vec![Seg::new(run, 0, value.to_owned())]
        };
        let chunk = Chunk::new(1, Text::new(segs));
        let chars = u32::try_from(chunk.text.chars()).map_err(|_| lost("length"))?;
        let router = Router::new(vec![Entry {
            inc: 1,
            version: 0,
            chars,
        }]);
        Self::install(router, &[chunk], Maps::default())
    }

    /// The field as an answer's chunks, in router order.
    pub fn install(router: Router, chunks: &[Chunk], maps: Maps) -> Result<Self, StorageError> {
        let mut field = Self {
            view: View::new(router),
            maps,
            own: None,
            counter: 0,
            offs: 1,
            records: BTreeMap::new(),
            work: Work::default(),
            #[cfg(feature = "bench")]
            controls: Controls::default(),
        };
        for chunk in chunks {
            for seg in &chunk.text.segs {
                field.work.placed += field.view.place(seg, State::Head)? as u64;
            }
        }
        Ok(field)
    }

    #[must_use]
    pub fn render(&self) -> String {
        self.view.render()
    }

    fn cell(&self, handle: Handle) -> Result<Cell, StorageError> {
        let (piece, item) = self.view.piece(handle)?;
        Ok(match &piece.cell {
            Cell::Keyed { run, off } => Cell::Keyed {
                run: Run::clone(run),
                off: off + i64::from(item),
            },
            Cell::Local { record, index } => Cell::Local {
                record: *record,
                index: index + item,
            },
        })
    }

    fn next(&mut self) -> i64 {
        self.counter += 1;
        self.counter
    }

    /// Inserts `text` before the shown char at `at`: a record whose chars are local, anchored at
    /// the cell before them.
    pub fn insert(&mut self, at: u64, text: &str) -> Result<i64, StorageError> {
        let counter = self.next();
        let mut record = Record::new(counter);
        self.put(&mut record, at, text)?;
        self.records.insert(counter, record);
        Ok(counter)
    }

    fn put(&mut self, record: &mut Record, at: u64, text: &str) -> Result<(), StorageError> {
        let (anchor, items) = match at.checked_sub(1).and_then(|left| self.view.shown(left)) {
            None => (Anchor::Start, 0),
            Some(left) => {
                let anchor = match self.cell(left)? {
                    Cell::Keyed { run, off } => Anchor::Key(run, off),
                    Cell::Local { record, index } => Anchor::Local(record, index),
                };
                (anchor, self.view.locate(left)? + 1)
            }
        };
        let index = record.chars();
        let handle = self.view.place_local(items, record.counter, index, text);
        record.inserts.push(Insert {
            anchor,
            index,
            len: u32::try_from(text.chars().count()).map_err(|_| lost("length"))?,
            handle,
        });
        Ok(())
    }

    /// Deletes the `len` shown chars from `at`: a record that hides each cell it names.
    pub fn delete(&mut self, at: u64, len: u64) -> Result<i64, StorageError> {
        let counter = self.next();
        let mut record = Record::new(counter);
        self.strike(&mut record, at, len)?;
        self.records.insert(counter, record);
        Ok(counter)
    }

    fn strike(&mut self, record: &mut Record, at: u64, len: u64) -> Result<(), StorageError> {
        let mut left = len;
        while left > 0 {
            let handle = self.view.shown(at).ok_or_else(|| lost("shown char"))?;
            let (piece, item) = self.view.piece(handle)?;
            let n = u64::from(piece.len - item).min(left);
            let target = match &piece.cell {
                Cell::Keyed { run, off } => Target::Key(Run::clone(run), off + i64::from(item), n),
                Cell::Local { record, index } => Target::Local(*record, index + item, n),
            };
            let n = usize::try_from(n).map_err(|_| lost("length"))?;
            self.view
                .change(handle, n, &mut |piece| piece.hidden += 1)?;
            self.work.hidden += n as u64;
            record.deletes.push(Delete {
                handle,
                len: u32::try_from(n).map_err(|_| lost("length"))?,
                target,
            });
            left -= n as u64;
        }
        Ok(())
    }

    /// A record's row bytes while it is unsent.
    pub fn encode(&self, record: &Record) -> Vec<u8> {
        record.encode(&|handle, len| self.view.text(handle, len))
    }

    /// The handle of a local cell, by its record and index.
    pub fn local(&self, record: i64, index: u32) -> Option<Handle> {
        self.records.get(&record)?.handle(index)
    }

    /// Applies what the deployment folded: each record's ops by its writer's index, in commit
    /// order, then the maps its re-keys made and the router it wrote. `own` is this writer's
    /// index once the field's dictionary gave it one, which its own keys take before anything is
    /// placed against them. A record of this device's raises its own cells to the head; a delete
    /// takes a cell out unless a local of its gap follows it, which keeps it as the gap's key.
    pub fn apply(
        &mut self,
        records: &[(u32, &[Op])],
        made: Vec<Map>,
        router: Router,
        own: Option<u32>,
    ) -> Result<(), StorageError> {
        if let (None, Some(index)) = (self.own, own) {
            self.resolve(index)?;
        }
        let mut read = FxHashSet::default();
        for (own, ops) in records {
            for op in *ops {
                match op {
                    Op::Insert { spans, text } => {
                        let mut rest = text.as_str();
                        for span in spans {
                            let cut = sequence::chunk::text::byte(rest, span.len);
                            let (head, tail) = rest.split_at(cut);
                            rest = tail;
                            let mut from = head;
                            for piece in self.current(span, *own, &mut read)? {
                                let cut = sequence::chunk::text::byte(from, piece.len);
                                let (part, after) = from.split_at(cut);
                                from = after;
                                let seg = Seg::new(piece.run, piece.off, part.to_owned());
                                self.work.placed += self.view.place(&seg, State::Head)? as u64;
                            }
                        }
                    }
                    Op::Delete { spans } => {
                        for span in spans {
                            for piece in self.current(span, *own, &mut read)? {
                                self.unhead(&piece)?;
                            }
                        }
                    }
                    Op::Mark { .. } => return Err(unmarked()),
                }
            }
        }
        self.adopt(made, router)
    }

    fn current(
        &mut self,
        span: &Span,
        own: u32,
        read: &mut FxHashSet<u32>,
    ) -> Result<Vec<Span>, StorageError> {
        let span = Span {
            run: resolve(&span.run, own),
            off: span.off,
            len: span.len,
        };
        let out = self.maps.current(&span, u32::MAX, read).map_err(engine)?;
        if out.len() != 1 || out.first().is_some_and(|piece| piece.run != span.run) {
            self.work.translated += 1;
        }
        Ok(out)
    }

    /// The head no longer holds the cells of `span`.
    fn unhead(&mut self, span: &Span) -> Result<(), StorageError> {
        let mut off = span.off;
        let end = span.off + i64::try_from(span.len).map_err(|_| lost("length"))?;
        while off < end {
            let Some(keyed) = self.view.held(&span.run, off)? else {
                off += 1;
                continue;
            };
            let n = (i64::from(keyed.rest) + 1).min(end - off);
            let mut at = keyed.handle;
            let stop = keyed.handle + u32::try_from(n).map_err(|_| lost("length"))?;
            while at < stop {
                let gap = self.view.local_follows(at)?;
                if gap {
                    self.view.change(at, 1, &mut |piece| {
                        piece.state = State::Gap;
                        piece.hidden += 1;
                    })?;
                    at += 1;
                } else {
                    self.view.remove(at, 1)?;
                    self.work.removed += 1;
                    at += 1;
                }
            }
            off += n;
        }
        Ok(())
    }

    /// Every key naming `Own` names the writer's index `own` from now on: the view's cells and
    /// the rows minted but not sent.
    fn resolve(&mut self, own: u32) -> Result<(), StorageError> {
        let names = |run: &Run| {
            run.iter()
                .any(|element| matches!(element, El::At(_, author) if author.who == Who::Own))
        };
        let pieces: Vec<(Handle, u32, Run, i64)> = self
            .view
            .pieces()
            .filter_map(|piece| match &piece.cell {
                Cell::Keyed { run, off } if names(run) => {
                    Some((piece.first, piece.len, Run::clone(run), *off))
                }
                _ => None,
            })
            .collect();
        for (handle, len, run, off) in pieces {
            self.view
                .rekey(handle, len as usize, &resolve(&run, own), off)?;
        }
        for record in self.records.values_mut() {
            if record.phase != Phase::Minted {
                continue;
            }
            for op in &mut record.row {
                let spans = match op {
                    Op::Insert { spans, .. } | Op::Delete { spans } | Op::Mark { spans, .. } => {
                        spans
                    }
                };
                for span in spans {
                    span.run = resolve(&span.run, own);
                }
            }
        }
        self.own = Some(own);
        Ok(())
    }

    /// C5: a folded record's ghosts are forgotten. Its targets lose its hide, and a gap's key
    /// no local follows any more goes.
    pub fn forget(&mut self, counter: i64) -> Result<(), StorageError> {
        let Some(record) = self.records.remove(&counter) else {
            return Ok(());
        };
        self.unhide(&record)
    }

    fn unhide(&mut self, record: &Record) -> Result<(), StorageError> {
        for delete in &record.deletes {
            for k in 0..delete.len {
                let handle = delete.handle + k;
                let Ok((piece, _)) = self.view.piece(handle) else {
                    continue;
                };
                let (state, hidden) = (piece.state, piece.hidden);
                if state == State::Gap && hidden <= 2 && !self.view.local_follows(handle)? {
                    self.view.remove(handle, 1)?;
                    self.work.removed += 1;
                    continue;
                }
                self.view.change(handle, 1, &mut |piece| {
                    piece.hidden = piece.hidden.saturating_sub(1);
                })?;
            }
        }
        Ok(())
    }

    /// A record the deployment refused (after the wire, never logged) leaves the view: its
    /// deletes show their targets again, and its chars go, each kept as a gap's key while a local
    /// follows it. Its revision is the caller's to keep (docs/spec/mutations/revisions.yaml).
    pub fn refuse(&mut self, counter: i64) -> Result<Option<Record>, StorageError> {
        let Some(record) = self.records.remove(&counter) else {
            return Ok(None);
        };
        self.unhide(&record)?;
        for insert in &record.inserts {
            for k in 0..insert.len {
                let handle = insert.handle + k;
                if self.view.piece(handle).is_err() {
                    continue;
                }
                if self.view.local_follows(handle)? {
                    self.view.change(handle, 1, &mut |piece| {
                        piece.state = State::Gap;
                        piece.hidden += 1;
                    })?;
                } else {
                    self.view.remove(handle, 1)?;
                    self.work.removed += 1;
                }
            }
        }
        Ok(Some(record))
    }

    /// Re-keys every keyed cell of an incarnation a map retired, and takes the router the fold
    /// wrote.
    fn adopt(&mut self, made: Vec<Map>, router: Router) -> Result<(), StorageError> {
        #[cfg(feature = "bench")]
        if self.controls.unadopted {
            self.view.router = router;
            for map in made {
                self.maps.insert(map);
            }
            return Ok(());
        }
        let mut moved = Vec::new();
        for map in &made {
            for (handle, run, off, len) in self.view.of(map.inc)? {
                let span = Span {
                    run,
                    off,
                    len: len as usize,
                };
                moved.push((handle, map.moved(&span).map_err(engine)?));
            }
        }
        self.view.router = router;
        for (handle, spans) in moved {
            let mut at = handle;
            for span in spans {
                self.view.rekey(at, span.len, &span.run, span.off)?;
                self.work.rekeyed += span.len as u64;
                at += u32::try_from(span.len).map_err(|_| lost("length"))?;
            }
        }
        for map in made {
            self.maps.insert(map);
        }
        Ok(())
    }

    /// The incarnation a cell's key names, for a report.
    pub fn inc(run: &[El]) -> Result<u32, StorageError> {
        inc_of(run)
    }
}

#[cold]
#[inline(never)]
fn unmarked() -> StorageError {
    StorageError::Invariant("marks reach the held field with lane 2".to_owned())
}
