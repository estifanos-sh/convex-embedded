//! A tree's ops at the fold (arch/writers/wtree.md). A tree is a list whose id index entries hold
//! each node's parent, so an ancestor walk reads index chunks alone. The last committed move stands; a move under the node itself or its subtree is no work,
//! the node left where it stood, which at a commit-order fold is never under it
//! (docs/spec/fields/conflicts.yaml, Cycle). A drop retracts the subtree without walking it, so an
//! op on a node one of whose ancestors holds no entry, or a put under one, is no work
//! (docs/spec/fields/conflicts.yaml, Retracted).

use crate::error::Error;

use super::super::items::{Hung, Item, ItemId, Node, Then};
use super::super::op::Op;
use super::super::text::Span;
use super::{Fold, Touched, inc_of, unkinded, unread};

impl Fold<'_> {
    /// One op of a tree's record by a call whose table `names` gives each place its index.
    pub(super) fn node(&mut self, op: &Op, names: &[u32]) -> Result<(), Error> {
        let mut docs = Touched::default();
        match op {
            Op::Nest {
                parent,
                spans,
                items,
            } => {
                let parent = parent.map(|parent| parent.resolved(names)).transpose()?;
                if self.standing(parent.as_ref(), &mut docs)? {
                    self.nest(parent, spans, items, names, &mut docs)?;
                }
            }
            Op::Hang { id, parent, span } => {
                let id = id.resolved(names)?;
                let parent = parent.map(|parent| parent.resolved(names)).transpose()?;
                self.hang(&id, parent, span, names, &mut docs)?;
            }
            Op::Drop { id } => self.prune(&id.resolved(names)?, &mut docs)?,
            Op::Ahead(inner) => match &**inner {
                Op::Drop { id } => {
                    let id = id.resolved(names)?;
                    if self.shelf(&id, &mut docs)?.get(&id).is_some() {
                        self.prune(&id, &mut docs)?;
                    } else {
                        self.keep(&id, Then::Drop, &mut docs)?;
                    }
                }
                Op::Hang { id, parent, span } => {
                    let id = id.resolved(names)?;
                    let parent = parent.map(|parent| parent.resolved(names)).transpose()?;
                    if self.shelf(&id, &mut docs)?.get(&id).is_some() {
                        self.hang(&id, parent, span, names, &mut docs)?;
                    } else {
                        self.keep_move(
                            &id,
                            span,
                            parent.map_or(Hung::Root, Hung::Under),
                            names,
                            &mut docs,
                        )?;
                    }
                }
                _ => return Err(unkinded(self.content)),
            },
            Op::Set { id, key, value } => {
                let id = id.resolved(names)?;
                if self.climb(&id, None, &mut docs)?.is_some() {
                    self.assign(&id, key, value.as_ref(), &mut docs)?;
                }
            }
            Op::Insert { .. }
            | Op::Delete { .. }
            | Op::Mark { .. }
            | Op::Put { .. }
            | Op::Move { .. }
            | Op::Keyed { .. } => return Err(unkinded(self.content)),
        }
        self.tally(docs);
        Ok(())
    }

    /// Whether `parent` stands, a root always.
    pub(super) fn standing(
        &mut self,
        parent: Option<&ItemId>,
        docs: &mut Touched,
    ) -> Result<bool, Error> {
        match parent {
            None => Ok(true),
            Some(parent) => Ok(self.climb(parent, None, docs)?.is_some()),
        }
    }

    /// The walk from `id` to its root: whether `under` stands on the way, `id` included; none
    /// when a node on the way holds no entry. Only the control without the cycle rule can make a
    /// cycle, whose nodes it reads as not standing. It stops at a node this record found standing
    /// unless `under` is one too and not yet met: every node above an owned one is owned, so
    /// `under` stands above it only then (flat-tree.md §2.4).
    fn climb(
        &mut self,
        id: &ItemId,
        under: Option<&ItemId>,
        docs: &mut Touched,
    ) -> Result<Option<bool>, Error> {
        let memo = self.acyclic();
        let mut at = Some(*id);
        let mut met = false;
        let mut path = std::mem::take(&mut self.path);
        path.clear();
        #[cfg(feature = "bench")]
        let mut seen = Vec::new();
        let stood = loop {
            let Some(node) = at else {
                break Some(met);
            };
            #[cfg(feature = "bench")]
            {
                if seen.contains(&node) {
                    break None;
                }
                seen.push(node);
            }
            met |= under == Some(&node);
            if memo
                && self.owned.contains(&node)
                && (met || under.is_none_or(|under| !self.owned.contains(under)))
            {
                break Some(met);
            }
            let Some(entry) = self.shelf(&node, docs)?.get(&node) else {
                break None;
            };
            at = entry.node.as_ref().ok_or_else(unnoded)?.parent;
            path.push(node);
            self.climbed += 1;
        };
        if memo && stood.is_some() {
            self.owned.extend(path.iter().copied());
            path.clear();
        }
        self.path = path;
        Ok(stood)
    }

    /// Nodes under `parent` at the keys `spans` name.
    fn nest(
        &mut self,
        parent: Option<ItemId>,
        spans: &[Span],
        items: &[Item],
        names: &[u32],
        docs: &mut Touched,
    ) -> Result<(), Error> {
        self.put(spans, items, names, Some(&Node { parent }), docs)?;
        Ok(())
    }

    /// A move of `id` under `parent` to the key `span` names: no work when the node or its new
    /// parent does not stand, or the parent stands under the node.
    fn hang(
        &mut self,
        id: &ItemId,
        parent: Option<ItemId>,
        span: &Span,
        names: &[u32],
        docs: &mut Touched,
    ) -> Result<(), Error> {
        if self.climb(id, None, docs)?.is_none() {
            return Ok(());
        }
        if let Some(to) = &parent {
            let Some(under) = self.climb(to, Some(id), docs)? else {
                return Ok(());
            };
            if under && self.acyclic() {
                self.cycles += 1;
                return Ok(());
            }
        }
        if !self.moved(id, span, names, docs)? {
            return Ok(());
        }
        if let Some(moved) = self
            .entry(id, docs)?
            .get_mut(id)
            .and_then(|placed| placed.node.as_mut())
        {
            moved.parent = parent;
        }
        Ok(())
    }

    /// A drop of `id` when it stands: its item taken and its entry removed, its subtree retracted
    /// with it.
    fn prune(&mut self, id: &ItemId, docs: &mut Touched) -> Result<(), Error> {
        let stands = self.climb(id, None, docs)?.is_some();
        self.owned.clear();
        if !stands {
            return Ok(());
        }
        if let Some(key) = self.locate(id, docs)? {
            let chunk = self.held.get_mut(&inc_of(&key.run)?).ok_or_else(unread)?;
            chunk.take(&self.router, &key)?;
            self.entry(id, docs)?.remove(id);
        }
        Ok(())
    }

    cfg_select! {
        feature = "bench" => {
            const fn acyclic(&self) -> bool {
                self.acyclic
            }
        }
        _ => {
            #[expect(
                clippy::unused_self,
                reason = "the bench build's control reads the fold"
            )]
            const fn acyclic(&self) -> bool {
                true
            }
        }
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unnoded() -> Error {
    Error::mismatch("a tree's index entry with no node")
}
