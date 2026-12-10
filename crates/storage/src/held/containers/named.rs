//! A writer's naming, renamed where the view holds it (docs/spec/sync/peers.yaml, Indexed).

use std::cmp::Ordering;
use std::collections::BTreeMap;

use rustc_hash::FxHashMap;
use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::Doc as Read;
use sequence::chunk::items::{Assigned, Hung, Ids, Index, ItemId, Kept, Placed, Then};
use sequence::chunk::key::{Author, El, Inc, Key, Run, Who};
use sequence::chunk::pages::Pages;
use sequence::chunk::router::Router;
use sequence::chunk::text::{Seg, Text};

use crate::error::StorageError;
use crate::held::flush::Doc;
use crate::held::session;
use crate::held::view::lost;

use super::{Containers, Docs, Undo};

/// Writer index `from` put as `to` in keys and ids.
#[derive(Clone, Copy)]
struct Rename {
    from: Who,
    to: Who,
}

/// What a renamed index chunk no longer routes, for the chunk it routes to.
#[derive(Clone)]
enum Moved {
    Entry(Placed),
    Kept(Kept),
    Set(Assigned),
}

/// A container's head documents renamed: its chunks, its ids, and the ids taken to another.
type Renamed = (Vec<(Inc, Chunk)>, Vec<(Inc, Ids)>, Vec<(Inc, Moved)>);

/// A retained landing renamed: its sequence, and its replaced docs and undo by place.
type Relanded = (u64, Vec<(usize, Docs)>, Vec<(usize, Undo)>);

impl Moved {
    fn put(self, ids: &mut Ids) {
        match self {
            Self::Entry(placed) => ids.set(placed),
            Self::Kept(kept) => ids.keep(kept),
            Self::Set(set) => ids.assign(set.id, &set.key, set.rank),
        }
    }
}

impl Rename {
    fn id(self, id: &mut ItemId) -> bool {
        let named = id.author.who() == self.from;
        if named {
            id.author = Author::new(self.to, id.author.minter());
        }
        named
    }

    fn named(self, id: &ItemId) -> bool {
        id.author.who() == self.from
    }

    fn names(self, run: &[El]) -> bool {
        run.iter().any(|element| {
            element
                .author()
                .is_some_and(|author| author.who() == self.from)
        })
    }

    fn run(self, run: &mut Run) {
        if !self.names(run) {
            return;
        }
        *run = run
            .iter()
            .map(|element| match element.author() {
                Some(author) if author.who() == self.from => element.named(self.to),
                _ => element.clone(),
            })
            .collect();
    }

    /// `text` renamed, whether it named the writer, and whether its segments still stand in key
    /// order.
    fn text(self, text: &mut Text, router: &Router) -> Result<(bool, bool), StorageError> {
        if !text.segs.iter().any(|seg| self.names(&seg.run)) {
            return Ok((false, true));
        }
        text.segs.each(&mut |seg| self.run(&mut seg.run));
        let mut ordered = true;
        let mut before: Option<&Seg> = None;
        for seg in &text.segs {
            if let Some(prev) = before {
                let last = (prev.end() - 1).max(prev.off);
                ordered &= router
                    .cmp(&Key::char(&prev.run, last), &seg.key())
                    .map_err(crate::fields::engine)?
                    == Ordering::Less;
            }
            before = Some(seg);
        }
        Ok((true, ordered))
    }

    /// Whether `chunk` names the writer, read without changing it.
    fn touches(self, chunk: &Chunk) -> bool {
        chunk.text.segs.iter().any(|seg| self.names(&seg.run))
            || chunk.ahead.segs.iter().any(|seg| self.names(&seg.run))
            || chunk
                .items
                .as_ref()
                .is_some_and(|held| held.list.iter().any(|item| self.named(&item.id)))
    }

    /// Whether `ids` names the writer, read without changing it.
    fn touches_ids(self, ids: &Ids) -> bool {
        let hung = |hung: &Hung| matches!(hung, Hung::Under(id) if self.named(id));
        ids.entries.iter().any(|placed| {
            self.named(&placed.id)
                || self.names(&placed.run)
                || placed
                    .node
                    .as_ref()
                    .and_then(|node| node.parent.as_ref())
                    .is_some_and(|parent| self.named(parent))
        }) || ids.kept.iter().any(|kept| {
            self.named(&kept.id)
                || matches!(&kept.then, Then::Move { run, parent, .. } if self.names(run) || hung(parent))
        }) || ids.sets.iter().any(|set| self.named(&set.id))
    }

    /// `chunk` renamed where it stands, and whether it named the writer. A key's name is read
    /// only once the rest of it is equal (`lean/Embedded/Named.lean`, `last_keeps`), so a chunk
    /// left out of key order is two writers' ties colliding, refused for the view to fold every
    /// record again.
    fn chunk(self, chunk: &mut Chunk, router: &Router) -> Result<bool, StorageError> {
        let (text, ordered) = self.text(&mut chunk.text, router)?;
        let (ahead, ahead_ordered) = self.text(&mut chunk.ahead, router)?;
        if !(ordered && ahead_ordered) {
            return Err(unordered());
        }
        let mut items = false;
        if let Some(held) = chunk.items.as_mut()
            && held.list.iter().any(|item| self.named(&item.id))
        {
            held.list.each(&mut |item| {
                self.id(&mut item.id);
            });
            items = true;
        }
        Ok(text || ahead || items)
    }

    /// `ids` renamed and put back in id order, whether it named the writer, and what it renamed
    /// that `index` routes to another chunk, taken out of it.
    fn ids(self, ids: &mut Ids, index: &Index) -> Result<(bool, Vec<(Inc, Moved)>), StorageError> {
        let hung = |hung: &Hung| matches!(hung, Hung::Under(id) if self.named(id));
        let entries = ids.entries.iter().any(|placed| {
            self.named(&placed.id)
                || self.names(&placed.run)
                || placed
                    .node
                    .as_ref()
                    .and_then(|node| node.parent.as_ref())
                    .is_some_and(|parent| self.named(parent))
        });
        let kept = ids.kept.iter().any(|kept| {
            self.named(&kept.id)
                || matches!(&kept.then, Then::Move { run, parent, .. } if self.names(run) || hung(parent))
        });
        let sets = ids.sets.iter().any(|set| self.named(&set.id));
        if !(entries || kept || sets) {
            return Ok((false, Vec::new()));
        }
        let number = ids.number;
        let routed = |id: &ItemId| -> Result<Option<Inc>, StorageError> {
            let to = index.find(id).map_err(crate::fields::engine)?;
            Ok((to != number).then_some(to))
        };
        let mut moved = Vec::new();
        if entries {
            let mut placed = Vec::with_capacity(ids.entries.len());
            for mut entry in ids.entries.iter().cloned() {
                let renamed = self.id(&mut entry.id);
                self.run(&mut entry.run);
                if let Some(parent) = entry.node.as_mut().and_then(|node| node.parent.as_mut()) {
                    self.id(parent);
                }
                match renamed.then(|| routed(&entry.id)).transpose()?.flatten() {
                    Some(to) => moved.push((to, Moved::Entry(entry))),
                    None => placed.push(entry),
                }
            }
            placed.sort_by(|a, b| a.id.order(&b.id));
            ids.entries = Pages::from(placed);
        }
        if kept {
            let mut held = Vec::with_capacity(ids.kept.len());
            for mut each in std::mem::take(&mut ids.kept) {
                let renamed = self.id(&mut each.id);
                if let Then::Move { run, parent, .. } = &mut each.then {
                    self.run(run);
                    if let Hung::Under(id) = parent {
                        self.id(id);
                    }
                }
                match renamed.then(|| routed(&each.id)).transpose()?.flatten() {
                    Some(to) => moved.push((to, Moved::Kept(each))),
                    None => held.push(each),
                }
            }
            held.sort_by(|a, b| a.id.order(&b.id));
            ids.kept = held.into();
        }
        if sets {
            let mut held = Vec::with_capacity(ids.sets.len());
            for mut set in std::mem::take(&mut ids.sets) {
                let renamed = self.id(&mut set.id);
                match renamed.then(|| routed(&set.id)).transpose()?.flatten() {
                    Some(to) => moved.push((to, Moved::Set(set))),
                    None => held.push(set),
                }
            }
            held.sort_by(|a, b| a.id.order(&b.id).then_with(|| a.key.cmp(&b.key)));
            ids.sets = held.into();
        }
        Ok((true, moved))
    }

    /// `docs` renamed where it stands, whether it named the writer, and the work it walked: its
    /// chunks keyed by `router` and its ids routed by `index` where it holds neither, an id
    /// routed to an ids document it lacks put in `fill`'s copy of that document.
    fn docs(
        self,
        docs: &mut Docs,
        (router, index): (&Router, &Index),
        fill: &dyn Fn(Inc) -> Ids,
    ) -> Result<(bool, usize), StorageError> {
        let Docs {
            router: own_router,
            index: own_index,
            chunks,
            ids,
            ..
        } = docs;
        let router = if own_router.entries().is_empty() {
            router
        } else {
            own_router
        };
        let index = if own_index.shelves().is_empty() {
            index
        } else {
            own_index
        };
        let mut walked = 0;
        let mut changed = false;
        for chunk in chunks.values_mut() {
            walked += 1 + chunk.text.segs.len() + chunk.ahead.segs.len();
            walked += chunk
                .items
                .as_ref()
                .map_or_default(|items| items.list.len());
            changed |= self.chunk(chunk, router)?;
        }
        let mut taken = Vec::new();
        for held in ids.values_mut() {
            walked += 1 + held.entries.len() + held.kept.len() + held.sets.len();
            let (named, moved) = self.ids(held, index)?;
            changed |= named;
            taken.extend(moved);
        }
        for (to, moved) in taken {
            moved.put(ids.entry(to).or_insert_with(|| fill(to)));
        }
        Ok((changed, walked))
    }

    /// Whether `docs` names the writer, read without changing it.
    fn touches_docs(self, docs: &Docs) -> bool {
        docs.chunks.values().any(|chunk| self.touches(chunk))
            || docs.ids.values().any(|ids| self.touches_ids(ids))
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unordered() -> StorageError {
    StorageError::Invariant("a naming left a chunk out of key order".to_owned())
}

impl Containers {
    /// docs/spec/sync/peers.yaml, Indexed: every key and id the view and its reads hold under
    /// writer index `from` put as `to` where they stand, which equals a fold of every pending
    /// record again with its ops renamed (`lean/Embedded/Named.lean`, `tied_fold`): a key's name
    /// is read last, so the rename keeps the order of every key the view holds (`last_keeps`).
    /// Each id is moved to the index chunk it now routes to, which its readers read too, for ids
    /// stand in id order, which reads the name. A chunk the scan finds out of key order, two
    /// writers' ties colliding, refuses the rename, and the view folds every record again.
    pub(super) fn renamed(&mut self, from: u32, to: u32) -> Result<(), StorageError> {
        let rename = Rename {
            from: Who::Index(from),
            to: Who::Index(to),
        };
        let mut rereads = Vec::new();
        let mut changed = false;
        let mut walked = 0;
        for (&at, view) in &mut self.view {
            let head = &self
                .containers
                .get(&at)
                .ok_or_else(|| lost("container"))?
                .head;
            let router = if view.router.entries().is_empty() {
                &head.router
            } else {
                &view.router
            };
            for chunk in view.chunks.values_mut() {
                walked += 1 + chunk.text.segs.len() + chunk.ahead.segs.len();
                walked += chunk
                    .items
                    .as_ref()
                    .map_or_default(|items| items.list.len());
                changed |= rename.chunk(chunk, router)?;
            }
            let index = if view.index.shelves().is_empty() {
                &head.index
            } else {
                &view.index
            };
            let mut taken = Vec::new();
            for (number, ids) in &mut view.ids {
                walked += 1 + ids.entries.len() + ids.kept.len() + ids.sets.len();
                let (renamed, moved) = rename.ids(ids, index)?;
                changed |= renamed;
                taken.extend(moved.into_iter().map(|(to, moved)| (*number, to, moved)));
            }
            for (number, to, moved) in taken {
                let ids = match view.ids.entry(to) {
                    std::collections::hash_map::Entry::Occupied(there) => there.into_mut(),
                    std::collections::hash_map::Entry::Vacant(room) => room.insert(
                        head.ids
                            .get(&to)
                            .cloned()
                            .unwrap_or_else(|| Ids::new(to, Vec::new())),
                    ),
                };
                moved.put(ids);
                rereads.push(((at, Read::Ids(number)), (at, Read::Ids(to))));
            }
        }
        let id = |id: ItemId| {
            let mut id = id;
            rename.id(&mut id).then_some(id)
        };
        walked += self.readers.renamed(&id) + self.fine.renamed(&id);
        self.folds.renamed += walked as u64;
        for (was, now) in rereads {
            self.readers.also(&was, now);
        }
        if changed {
            self.shifted.set(true);
        }
        Ok(())
    }

    /// Whether the head holds a key or id under writer index `index`: one walk of its documents,
    /// at a change of writer alone.
    pub(super) fn heads(&self, index: u32) -> bool {
        let rename = Rename {
            from: Who::Index(index),
            to: Who::Index(index),
        };
        self.containers.values().map(|held| &held.head).any(|head| {
            head.chunks.values().any(|chunk| rename.touches(chunk))
                || head.ids.values().any(|ids| rename.touches_ids(ids))
        })
    }

    /// docs/spec/sync/reclaim.yaml, Owners: every key and id the head holds under writer index
    /// `from` put as `to`, each changed document saved, and the view folded again over it. A bare
    /// answer folds an own record into the head (docs/spec/fields/log.yaml, Born), so the head
    /// holds a writer's items under the index the view held them under then; a writer that
    /// retires or is named takes them there too, or the view's next fold would read them under
    /// the index it left. The retained landings a live client's base reads beneath the head are
    /// renamed with it: each keyed container's replaced docs, and the ops taking a sequence
    /// container back, made from the docs they would walk and renamed as ops. Each document naming
    /// the writer is renamed as a copy, and the head and its landings take the copies only once
    /// every one renamed, so a refusal leaves them as they stood. Nothing indexes which documents
    /// name a writer, so every one is read, and counted.
    pub(super) fn rename_head(&mut self, from: u32, to: u32) -> Result<(), StorageError> {
        let rename = Rename {
            from: Who::Index(from),
            to: Who::Index(to),
        };
        let mut walked = 0usize;
        let mut renamed: BTreeMap<usize, Renamed> = BTreeMap::new();
        for (&at, held) in &self.containers {
            let head = &held.head;
            let mut chunks = Vec::new();
            for (inc, chunk) in &head.chunks {
                walked += 1 + chunk.text.segs.len() + chunk.ahead.segs.len();
                walked += chunk
                    .items
                    .as_ref()
                    .map_or_default(|items| items.list.len());
                if !rename.touches(chunk) {
                    continue;
                }
                let mut copy = chunk.clone();
                if rename.chunk(&mut copy, &head.router)? {
                    chunks.push((*inc, copy));
                }
            }
            let mut ids = Vec::new();
            let mut taken = Vec::new();
            for (number, held) in &head.ids {
                walked += 1 + held.entries.len() + held.kept.len() + held.sets.len();
                if !rename.touches_ids(held) {
                    continue;
                }
                let mut copy = held.clone();
                let (named, moved) = rename.ids(&mut copy, &head.index)?;
                if named {
                    ids.push((*number, copy));
                }
                taken.extend(moved);
            }
            renamed.insert(at, (chunks, ids, taken));
        }
        let (landings, work) = self.renamed_landings(rename, (from, to), &renamed)?;
        walked += work;
        self.folds.renamed += walked as u64;
        for (sequence, replaced, undo) in landings {
            let Some(landing) = self.retained.get_mut(&sequence) else {
                continue;
            };
            for (k, docs) in replaced {
                if let Some(slot) = landing.replaced.get_mut(k) {
                    slot.1 = docs;
                }
            }
            for (k, each) in undo {
                if let Some(slot) = landing.undo.get_mut(k) {
                    *slot = each;
                }
            }
            self.unsaved_landings.insert(sequence);
        }
        for (at, (chunks, ids, taken)) in renamed {
            let head = &mut self
                .containers
                .get_mut(&at)
                .ok_or_else(|| lost("container"))?
                .head;
            for (inc, chunk) in chunks {
                head.chunks.insert(inc, chunk);
                self.unsaved_docs.insert((at, Doc::Chunk, inc));
            }
            for (number, held) in ids {
                head.ids.insert(number, held);
                self.unsaved_docs.insert((at, Doc::Ids, number));
            }
            for (to, moved) in taken {
                let ids = head
                    .ids
                    .entry(to)
                    .or_insert_with(|| Ids::new(to, Vec::new()));
                moved.put(ids);
                self.unsaved_docs.insert((at, Doc::Ids, to));
            }
        }
        self.unkeep();
        self.refold.mark(true);
        Ok(())
    }

    /// The retained landings' documents and ops naming writer index `from`, each put as `to` in a
    /// copy, by landing and place, over `renamed`, the head's copies; and the work walked. An id
    /// a replaced document routes to an ids document it lacks goes in that document as it stood
    /// before the landing: the next landing's replaced one, else the renamed head's.
    fn renamed_landings(
        &self,
        rename: Rename,
        (from, to): (u32, u32),
        renamed: &BTreeMap<usize, Renamed>,
    ) -> Result<(Vec<Relanded>, usize), StorageError> {
        let mut walked = 0;
        let mut landings = Vec::new();
        let mut later: FxHashMap<usize, FxHashMap<Inc, Ids>> = FxHashMap::default();
        let none = FxHashMap::default();
        for (sequence, landing) in self.retained.iter().rev() {
            let mut replaced = Vec::new();
            for (k, (at, docs)) in landing.replaced.iter().enumerate() {
                let head = &self
                    .containers
                    .get(at)
                    .ok_or_else(|| lost("container"))?
                    .head;
                let (_, ids, taken) = renamed.get(at).ok_or_else(|| lost("container"))?;
                let after = later.get(at).unwrap_or(&none);
                let fill = |number: Inc| {
                    after.get(&number).cloned().unwrap_or_else(|| {
                        let mut filled = ids
                            .iter()
                            .find(|(each, _)| *each == number)
                            .map(|(_, copy)| copy.clone())
                            .or_else(|| head.ids.get(&number).cloned())
                            .unwrap_or_else(|| Ids::new(number, Vec::new()));
                        for (into, moved) in taken {
                            if *into == number {
                                moved.clone().put(&mut filled);
                            }
                        }
                        filled
                    })
                };
                if !rename.touches_docs(docs) {
                    walked += docs.chunks.len() + docs.ids.len();
                    continue;
                }
                let mut copy = docs.clone();
                let (named, work) = rename.docs(&mut copy, (&head.router, &head.index), &fill)?;
                walked += work;
                if named {
                    replaced.push((k, copy));
                }
            }
            for (k, (at, docs)) in landing.replaced.iter().enumerate() {
                let docs = replaced
                    .iter()
                    .find(|(each, _)| *each == k)
                    .map_or(docs, |(_, copy)| copy);
                let after = later.entry(*at).or_default();
                for (number, held) in &docs.ids {
                    after.insert(*number, held.clone());
                }
            }
            let mut undo = Vec::new();
            for (k, each) in landing.undo.iter().enumerate() {
                let kind = self.containers.get(&each.at).map(|held| &held.kind);
                let mut ops = each.ops(kind)?.to_vec();
                walked += ops.len();
                if session::moved(&mut ops, from, to) {
                    undo.push((
                        k,
                        Undo {
                            at: each.at,
                            content: each.content,
                            was: Docs::default(),
                            now: Docs::default(),
                            touched: Vec::new(),
                            ops: std::cell::OnceCell::from(ops),
                        },
                    ));
                }
            }
            if !(replaced.is_empty() && undo.is_empty()) {
                landings.push((*sequence, replaced, undo));
            }
        }
        Ok((landings, walked))
    }
}
