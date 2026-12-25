//! What the folds after a kept one touched, as `component/chunked/later.ts` reads it, by single
//! characters and by every pair of slots: walked from the newest record back
//! (docs/spec/fields/log.yaml, Follow).

use std::collections::HashSet;

use sequence::Kind;
use sequence::chunk::fold::named;
use sequence::chunk::items::{Item, ItemId};
use sequence::chunk::key::{Run, resolve};
use sequence::chunk::keyed::Edit;
use sequence::chunk::op::{Landed, Op};
use sequence::chunk::text::Span;
use value::Value;

type Char = (Vec<String>, Run, i64);

/// An edit's part of the field, by its path: one slot written, all at and under it cleared, or a
/// text housed there typed in.
#[derive(Clone, Copy, PartialEq)]
enum Way {
    Writes,
    Clears,
    Types,
}

pub(super) struct Later<'a> {
    kind: &'a Kind,
    gone: HashSet<Char>,
    painted: HashSet<(String, Char)>,
    touched: Vec<(Vec<String>, Way)>,
    felled: HashSet<Vec<String>>,
}

impl<'a> Later<'a> {
    pub(super) fn of(kind: &'a Kind) -> Self {
        Self {
            kind,
            gone: HashSet::new(),
            painted: HashSet::new(),
            touched: Vec::new(),
            felled: HashSet::new(),
        }
    }

    fn touch(&mut self, path: Vec<String>, way: Way) -> bool {
        let apart = self.touched.iter().all(|(other, theirs)| {
            let cleared = way == Way::Clears && other.starts_with(&path)
                || *theirs == Way::Clears && path.starts_with(other);
            let written = way == Way::Writes && *theirs == Way::Writes && path == *other;
            !cleared && !written
        });
        self.touched.push((path, way));
        apart
    }

    /// Whether no node of the tree `op` writes in is dropped later.
    fn steady(&mut self, op: &Op, address: &[String]) -> bool {
        let item = address.iter().position(|key| key.starts_with('$'));
        let tree = address
            .get(..item.unwrap_or(address.len()))
            .unwrap_or_default();
        let mut kind = Some(self.kind);
        for key in tree {
            kind = kind.and_then(|kind| kind.field(key));
        }
        if !matches!(kind, Some(Kind::Tree(_))) {
            return true;
        }
        if matches!(op, Op::Drop { .. }) {
            self.felled.insert(tree.to_vec());
            return true;
        }
        !self.felled.contains(tree)
    }

    fn slots(&mut self, op: &Op, address: &[String], index: u32) -> Result<bool, sequence::Error> {
        let item = |id: &ItemId| -> Result<Vec<String>, sequence::Error> {
            let mut path = address.to_vec();
            path.push(format!("${}", id.resolved(&[index])?.text()));
            Ok(path)
        };
        let under = |mut path: Vec<String>, key: String| {
            path.push(key);
            path
        };
        // No key of an item is spelled as its seat, or as a member of a set.
        let seat = || "\0seat".to_owned();
        Ok(match op {
            Op::Insert { .. } | Op::Delete { .. } | Op::Mark { .. } => {
                self.touch(address.to_vec(), Way::Types)
            }
            Op::Put { items, .. } | Op::Nest { items, .. } => {
                let mut apart = true;
                for Item { id, value, .. } in items {
                    apart &= self.touch(under(item(id)?, seat()), Way::Writes);
                    if let Value::Object(fields) = value {
                        for (key, _) in fields.iter() {
                            apart &= self.touch(under(item(id)?, key.to_string()), Way::Writes);
                        }
                    }
                }
                apart
            }
            Op::Move { id, .. } | Op::Hang { id, .. } => {
                self.touch(under(item(id)?, seat()), Way::Writes)
            }
            Op::Drop { items } => {
                let mut apart = true;
                for id in items.ids() {
                    apart &= self.touch(item(&id)?, Way::Clears);
                }
                apart
            }
            Op::Set { id, key, .. } => self.touch(under(item(id)?, key.clone()), Way::Writes),
            Op::Keyed {
                item: id,
                path,
                edit,
            } => {
                let mut at = match id {
                    Some(id) => item(id)?,
                    None => address.to_vec(),
                };
                at.extend(path.iter().cloned());
                match edit {
                    Edit::Unset => self.touch(at, Way::Clears),
                    Edit::Add(value) | Edit::Remove(value) => {
                        self.touch(under(at, format!("\0{value:?}")), Way::Writes)
                    }
                    Edit::Assign(_) | Edit::Count(_) | Edit::Reach => self.touch(at, Way::Writes),
                }
            }
            Op::Ahead(_) => false,
        })
    }

    /// Whether no edit of `landed` touches what a later record did.
    pub(super) fn leaves(&mut self, landed: &Landed) -> Result<bool, sequence::Error> {
        for edited in landed.edits.iter().rev() {
            let address =
                named(&edited.address, &[landed.index])?.unwrap_or_else(|| edited.address.clone());
            for op in edited.ops.iter().rev() {
                if !self.steady(op, &address) || !self.slots(op, &address, landed.index)? {
                    return Ok(false);
                }
                let chars = |spans: &[Span]| -> Result<Vec<Char>, sequence::Error> {
                    let mut out = Vec::new();
                    for span in spans {
                        let run = resolve(&span.run, &[landed.index])?;
                        for off in (span.off..).take(span.len) {
                            out.push((address.clone(), Run::clone(&run), off));
                        }
                    }
                    Ok(out)
                };
                let left = match op {
                    Op::Insert { spans, .. } => {
                        chars(spans)?.iter().all(|each| !self.gone.contains(each))
                    }
                    Op::Delete { spans } => {
                        self.gone.extend(chars(spans)?);
                        true
                    }
                    Op::Mark { key, spans, .. } => {
                        let mut left = false;
                        for each in chars(spans)? {
                            let gone = self.gone.contains(&each);
                            left |= self.painted.insert((key.clone(), each)) && !gone;
                        }
                        left
                    }
                    _ => true,
                };
                if !left {
                    return Ok(false);
                }
            }
        }
        Ok(true)
    }
}
