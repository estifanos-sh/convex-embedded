//! A writer's naming, renamed where the view holds it (docs/spec/sync/peers.yaml, Indexed).

use std::cmp::Ordering;

use sequence::chunk::codec::Chunk;
use sequence::chunk::fold::Doc as Read;
use sequence::chunk::items::{Assigned, Hung, Ids, Index, Item, ItemId, Kept, Placed, Then};
use sequence::chunk::key::{El, Inc, Key, Run, Who};
use sequence::chunk::pages::Pages;
use sequence::chunk::router::Router;
use sequence::chunk::text::{Seg, Text};

use crate::error::StorageError;
use crate::held::view::lost;

use super::Containers;

/// Writer index `from` put as `to` in keys and ids.
#[derive(Clone, Copy)]
struct Rename {
    from: Who,
    to: Who,
}

/// What a renamed index chunk no longer routes, for the chunk it routes to.
enum Moved {
    Entry(Placed),
    Kept(Kept),
    Set(Assigned),
}

impl Rename {
    fn id(self, id: &mut ItemId) -> bool {
        let named = id.author.who == self.from;
        if named {
            id.author.who = self.to;
        }
        named
    }

    fn named(self, id: &ItemId) -> bool {
        id.author.who == self.from
    }

    fn names(self, run: &[El]) -> bool {
        run.iter()
            .any(|element| matches!(element, El::At(_, author) if author.who == self.from))
    }

    fn run(self, run: &mut Run) {
        if !self.names(run) {
            return;
        }
        *run = run
            .iter()
            .map(|element| match element {
                El::At(position, author) if author.who == self.from => {
                    let mut author = *author;
                    author.who = self.to;
                    El::At(*position, author)
                }
                other => other.clone(),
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

    /// `chunk` renamed and put back in key order, whether it named the writer, and whether it
    /// stands out of order: a chunk holding marks, whose stretches count chars in key order.
    fn chunk(self, chunk: &mut Chunk, router: &Router) -> Result<(bool, bool), StorageError> {
        let (text, ordered) = self.text(&mut chunk.text, router)?;
        let (ahead, ahead_ordered) = self.text(&mut chunk.ahead, router)?;
        let mut items = false;
        if let Some(held) = chunk.items.as_mut()
            && held.list.iter().any(|item| self.named(&item.id))
        {
            held.list.each(&mut |item| {
                self.id(&mut item.id);
            });
            items = true;
        }
        if !ahead_ordered {
            sorted(&mut chunk.ahead, None, router)?;
        }
        if !ordered {
            if !chunk.marks.stretches.is_empty() {
                return Ok((true, true));
            }
            sorted(
                &mut chunk.text,
                chunk.items.as_mut().map(|items| &mut items.list),
                router,
            )?;
        }
        Ok((text || ahead || items, false))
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
            ids.kept = held;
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
            ids.sets = held;
        }
        Ok((true, moved))
    }
}

/// `text`'s segments in key order, each segment's items, one a char, moved with it: a rename
/// moves whole segments, every key under a char of a run moving with the run.
fn sorted(
    text: &mut Text,
    items: Option<&mut Pages<Item>>,
    router: &Router,
) -> Result<(), StorageError> {
    let mut held = items.as_deref().into_iter().flat_map(Pages::iter);
    let mut segs: Vec<(Seg, Vec<Item>)> = text
        .segs
        .iter()
        .map(|seg| (seg.clone(), held.by_ref().take(seg.len).cloned().collect()))
        .collect();
    let mut failed = None;
    segs.sort_by(|(a, _), (b, _)| {
        router.cmp(&a.key(), &b.key()).unwrap_or_else(|refused| {
            failed.get_or_insert(refused);
            Ordering::Equal
        })
    });
    if let Some(refused) = failed {
        return Err(crate::fields::engine(refused));
    }
    let (segs, parts): (Vec<Seg>, Vec<Vec<Item>>) = segs.into_iter().unzip();
    text.segs = Pages::from(segs);
    if let Some(items) = items {
        *items = Pages::from(parts.into_iter().flatten().collect::<Vec<Item>>());
    }
    Ok(())
}

impl Containers {
    /// docs/spec/sync/peers.yaml, Indexed: every key and id the view and its reads hold under
    /// writer index `from` put as `to` where they stand, which equals a fold of every pending
    /// record again with its ops renamed wherever the rename keeps the order of what the view
    /// holds (`lean/Embedded/Named.lean`, `rename_fold`, `indexed_keeps`). Where it does not, two
    /// writers' keys tied at one position (`tie_moves`), the chunk is put back in key order and
    /// each id is moved to the index chunk it now routes to, which its readers read too; a rich
    /// text's chunk, whose marks count its chars in order, folds again from the head with the
    /// records that read it.
    pub(super) fn renamed(&mut self, from: u32, to: u32) -> Result<(), StorageError> {
        let rename = Rename {
            from: Who::Index(from),
            to: Who::Index(to),
        };
        let mut apart = Vec::new();
        let mut rereads = Vec::new();
        let mut changed = false;
        let mut walked = 0;
        for (at, view) in self.view.iter_mut().enumerate() {
            let head = self.head.get(at).ok_or_else(|| lost("container"))?;
            let router = if view.router.entries().is_empty() {
                &head.router
            } else {
                &view.router
            };
            for (inc, chunk) in &mut view.chunks {
                walked += 1 + chunk.text.segs.len() + chunk.ahead.segs.len();
                walked += chunk
                    .items
                    .as_ref()
                    .map_or_default(|items| items.list.len());
                let (renamed, out) = rename.chunk(chunk, router)?;
                changed |= renamed;
                if out {
                    apart.push((at, Read::Chunk(*inc)));
                }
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
                match moved {
                    Moved::Entry(placed) => ids.set(placed),
                    Moved::Kept(kept) => ids.keep(kept),
                    Moved::Set(set) => ids.assign(set.id, &set.key, set.rank),
                }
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
        if !apart.is_empty() {
            self.naming = true;
            self.dirty.extend(apart);
        }
        Ok(())
    }
}
