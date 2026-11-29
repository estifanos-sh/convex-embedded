//! A client's write, rebase and jump.

use crate::error::StorageError;
use crate::held::fine::Reading;
use crate::held::flush::{Doc, relaid};
use crate::held::record::Mutation;
use crate::held::view::lost;
use sequence::chunk::fold::{self, Doc as Read};
use sequence::chunk::key::Inc;
use value::Value;

use super::{Containers, Docs, Draft, Head, Landed, Traces, undeclared};

impl Containers {
    /// Writes the whole value `written` as `client`'s call in `mutation`, against its base at
    /// `version`: a record of the diff, or none when it changes nothing. Its keys and ids are
    /// minted now.
    pub fn write(
        &mut self,
        written: &Value,
        version: u64,
        client: u32,
        mutation: Mutation,
    ) -> Result<Option<i64>, StorageError> {
        let edits = self.edits(written, version, client)?;
        if edits.is_empty() {
            return Ok(None);
        }
        self.counter += 1;
        self.sequence += 1;
        let mut record = Draft::new(self.counter, mutation, client, self.sequence, edits);
        record.stamp = self.frames.stamp;
        self.fresh()?;
        let mut view = std::mem::take(&mut self.view);
        let mut traced = self.traces.take().unwrap_or_default();
        let folded = self.fold_into(&[], &[], &mut view, &[&record], &mut traced);
        self.view = view;
        self.stale |= folded.is_err();
        if let Some(refused) = folded? {
            self.counter -= 1;
            self.sequence -= 1;
            self.dirty.extend(
                traced
                    .docs
                    .into_iter()
                    .filter(|(_, _, doc)| Reading::decode(doc).is_none())
                    .map(|(_, at, doc)| (at, doc)),
            );
            return Err(refused);
        }
        self.ranks.insert(self.rank(&record), record.dot());
        self.folds.records += 1;
        self.unsaved_records.insert(record.dot());
        self.records.insert(record.counter, record);
        self.note(&traced);
        self.recycle(traced);
        Ok(Some(self.counter))
    }

    /// render(head ⊕ diff(B, `argument`)): the argument the handler runs on again when the
    /// window is not empty (build5.md §9.3). The diff folds over the view as a layer of its own,
    /// holding only what it reads, so the view stays as it is.
    pub fn rebase(
        &mut self,
        argument: &Value,
        version: u64,
        client: u32,
    ) -> Result<Value, StorageError> {
        self.fresh()?;
        let base = self.base(version, client)?;
        self.counted(&base);
        let mut offs = self.offs;
        let edits = fold::diff(
            &self.kind,
            &self.under(&base),
            argument,
            self.author(),
            &mut offs,
        )
        .map_err(crate::fields::engine)?;
        drop(base);
        let mut over = vec![Docs::default(); self.head.len()];
        let record = Draft::new(
            self.counter + 1,
            Mutation::default(),
            client,
            self.sequence + 1,
            edits,
        );
        self.fold_into(
            &[],
            &self.view,
            &mut over,
            &[&record],
            &mut Traces::default(),
        )?;
        fold::render(&self.kind, &self.layered(&self.view, &over)).map_err(crate::fields::engine)
    }

    /// A head lands as a clean jump: each container's docs the answer carries, by its address,
    /// replace the head's,
    /// its maps join the head's, the records stay pending. `own` is this writer's index once
    /// the field's dictionary gave it one; a key or id the pending records minted under `Who::OWN`
    /// names it from then on.
    #[expect(
        clippy::too_many_lines,
        reason = "one pass over the four kinds of document a head carries, each kept beside its twin"
    )]
    pub fn jump(
        &mut self,
        heads: Vec<(Vec<String>, Head)>,
        own: Option<u32>,
    ) -> Result<(), StorageError> {
        if self.own.is_none()
            && let Some(own) = own
        {
            self.owned(own);
        }
        self.sequence += 1;
        self.frames.absorb(&heads);
        let mut landing = Landed::default();
        for (address, head) in heads {
            let at = self
                .addresses
                .iter()
                .position(|held| *held == address)
                .ok_or_else(undeclared)?;
            let docs = self.head.get_mut(at).ok_or_else(|| lost("container"))?;
            let mut was = Docs {
                router: docs.router.clone(),
                index: docs.index.clone(),
                directory: docs.directory.clone(),
                ..Docs::default()
            };
            let before = self
                .was
                .get_mut(at)
                .ok_or_else(|| lost("container"))?
                .get_or_insert_with(|| Docs {
                    router: docs.router.clone(),
                    index: docs.index.clone(),
                    directory: docs.directory.clone(),
                    maps: docs.maps.clone(),
                    ..Docs::default()
                });
            self.unsaved_shapes.insert(at);
            self.reshaped.insert(at);
            let touched: Vec<Inc> = head.chunks.iter().map(|chunk| chunk.inc).collect();
            for chunk in head.chunks {
                self.replaced.insert((at, Read::Chunk(chunk.inc)));
                self.unsaved_docs.insert((at, Doc::Chunk, chunk.inc));
                let inc = chunk.inc;
                if let Some(old) = docs.chunks.insert(inc, chunk) {
                    if !self.added.contains(&(at, Read::Chunk(inc))) {
                        before.chunks.entry(old.inc).or_insert_with(|| old.clone());
                    }
                    was.chunks.insert(old.inc, old);
                } else if !before.chunks.contains_key(&inc) {
                    self.added.insert((at, Read::Chunk(inc)));
                }
            }
            for ids in head.ids {
                self.replaced.insert((at, Read::Ids(ids.number)));
                self.unsaved_docs.insert((at, Doc::Ids, ids.number));
                let number = ids.number;
                if let Some(old) = docs.ids.insert(number, ids) {
                    if !self.added.contains(&(at, Read::Ids(number))) {
                        before.ids.entry(old.number).or_insert_with(|| old.clone());
                    }
                    was.ids.insert(old.number, old);
                } else if !before.ids.contains_key(&number) {
                    self.added.insert((at, Read::Ids(number)));
                }
            }
            for slots in head.slots {
                self.replaced.insert((at, Read::Slots(slots.number)));
                self.unsaved_docs.insert((at, Doc::Slots, slots.number));
                let number = slots.number;
                if let Some(old) = docs.slots.insert(number, slots) {
                    if !self.added.contains(&(at, Read::Slots(number))) {
                        before
                            .slots
                            .entry(old.number)
                            .or_insert_with(|| old.clone());
                    }
                    was.slots.insert(old.number, old);
                } else if !before.slots.contains_key(&number) {
                    self.added.insert((at, Read::Slots(number)));
                }
            }
            for map in head.maps {
                self.retired.insert((at, map.inc));
                self.unsaved_docs.insert((at, Doc::Chunk, map.inc));
                self.unsaved_maps.push((at, map.clone()));
                if let Some(old) = docs.chunks.remove(&map.inc) {
                    if !self.added.contains(&(at, Read::Chunk(map.inc))) {
                        before.chunks.entry(old.inc).or_insert_with(|| old.clone());
                    }
                    was.chunks.entry(old.inc).or_insert(old);
                }
                docs.maps.insert(map);
            }
            docs.router = head.router;
            docs.index = head.index;
            if relaid(&docs.directory, &head.directory) {
                self.unsaved_directories.insert(at);
            }
            docs.directory = head.directory;
            let content = *self.contents.get(at).ok_or_else(|| lost("container"))?;
            landing.keep(at, content, was, docs, &touched);
        }
        self.retained.insert(self.sequence, landing);
        self.collect();
        Ok(())
    }
}
