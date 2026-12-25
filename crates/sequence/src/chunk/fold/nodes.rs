//! docs/spec/fields/conflicts.yaml, Cycle, Retracted

use crate::error::Error;

use super::super::items::{Hung, ItemId, Node};
use super::super::op::Op;
use super::super::text::Span;
use super::{Fold, Touched, unkinded};

impl Fold<'_> {
    pub(super) fn noded(
        &mut self,
        op: &Op,
        names: &[u32],
        docs: &mut Touched,
    ) -> Result<bool, Error> {
        let resolved = |parent: &Option<ItemId>| {
            parent
                .as_ref()
                .map(|parent| parent.resolved(names))
                .transpose()
        };
        match op {
            Op::Nest {
                parent,
                spans,
                items,
            } => {
                let parent = resolved(parent)?;
                Ok(self.standing(parent.as_ref(), docs)?
                    && self.put(spans, items, names, Some(&Node { parent }), docs)?)
            }
            Op::Hang { id, parent, span } => {
                self.hang(&id.resolved(names)?, resolved(parent)?, span, names, docs)
            }
            Op::Drop { items } => {
                let mut whole = true;
                for id in items.ids() {
                    whole &= self.prune(&id.resolved(names)?, docs)?;
                }
                Ok(whole)
            }
            Op::Ahead(inner) => {
                let Op::Hang { id, parent, span } = &**inner else {
                    return Err(unkinded(self.content));
                };
                let parent = resolved(parent)?.map_or(Hung::Root, Hung::Under);
                self.keep_move(&id.resolved(names)?, span, parent, names, docs)?;
                Ok(false)
            }
            Op::Set { id, key, value } => {
                let id = id.resolved(names)?;
                Ok(self.climb(&id, None, docs)?.is_some()
                    && self.assign(&id, key, value.as_ref(), docs)?)
            }
            Op::Keyed {
                item: Some(id),
                path,
                edit,
            } => {
                let id = id.resolved(names)?;
                Ok(self.climb(&id, None, docs)?.is_some() && self.nested(&id, path, edit, docs)?)
            }
            Op::Insert { .. }
            | Op::Delete { .. }
            | Op::Mark { .. }
            | Op::Put { .. }
            | Op::Move { .. }
            | Op::Keyed { item: None, .. } => Err(unkinded(self.content)),
        }
    }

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

    fn climb(
        &mut self,
        id: &ItemId,
        under: Option<&ItemId>,
        docs: &mut Touched,
    ) -> Result<Option<bool>, Error> {
        let mut at = Some(*id);
        let mut met = false;
        let mut path = std::mem::take(&mut self.path);
        path.clear();
        let stood = loop {
            let Some(node) = at else {
                break Some(met);
            };
            met |= under == Some(&node);
            if self.owned.contains(&node)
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
        if stood.is_some() {
            self.owned.extend(path.iter().copied());
            path.clear();
        }
        self.path = path;
        Ok(stood)
    }

    fn hang(
        &mut self,
        id: &ItemId,
        parent: Option<ItemId>,
        span: &Span,
        names: &[u32],
        docs: &mut Touched,
    ) -> Result<bool, Error> {
        if self.climb(id, None, docs)?.is_none() {
            return Ok(false);
        }
        if let Some(to) = &parent {
            let Some(under) = self.climb(to, Some(id), docs)? else {
                return Ok(false);
            };
            if under {
                self.cycles += 1;
                return Ok(false);
            }
        }
        if !self.moved(id, span, names, docs)? {
            return Ok(false);
        }
        self.entry(id, docs)?.update(id, |placed| {
            if let Some(moved) = placed.node.as_mut() {
                moved.parent = parent;
            }
        });
        Ok(true)
    }

    fn prune(&mut self, id: &ItemId, docs: &mut Touched) -> Result<bool, Error> {
        let shared = self.owned.contains(id);
        let stands = self.climb(id, None, docs)?.is_some();
        if shared {
            self.owned.clear();
        } else {
            self.owned.remove(id);
        }
        if !stands {
            return Ok(false);
        }
        self.dropped(id, docs)
    }
}

#[cold]
#[optimize(size)]
#[inline(never)]
fn unnoded() -> Error {
    Error::mismatch("a tree's index entry with no node")
}
