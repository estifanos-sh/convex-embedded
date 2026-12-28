//! docs/spec/fields/log.yaml, Faithful; docs/spec/fields/conflicts.yaml, Tombstone

use std::collections::{BTreeMap, BTreeSet};

use value::{Reader, Value, Writer as Bytes};

use super::wire::{edits, kind, write_each, write_edits, write_keys};
use crate::chunk::fold::{self as chunked, kind_at};
use crate::chunk::items::ItemId;
use crate::chunk::key::Tie;
use crate::chunk::keyed::Edit;
use crate::chunk::op::Op;
use crate::error::Error;
use crate::fold::{Edited, unwrapped};
use crate::schema::Kind;

/// docs/spec/fields/log.yaml, Faithful
pub(super) struct Query {
    kind: Kind,
    own: u32,
    tie: Tie,
    rows: Vec<Edited>,
}

pub(super) struct Answered<'r> {
    /// docs/spec/runtime/limits/transactions.yaml, Ranged
    commands: usize,
    targets: BTreeSet<String>,
    claims: Vec<Claim<'r>>,
    moved: Vec<Difference<'r>>,
    /// docs/spec/fields/merge.yaml, Last
    ordered: Vec<Edited>,
    /// docs/spec/mutations/revisions.yaml, Patch
    undone: Option<Vec<Edited>>,
    tie: Tie,
}

/// docs/spec/fields/log.yaml, Faithful
enum Claim<'r> {
    Text(&'r str),
    Item(&'r Value),
    Key(String, &'r Value),
    Element(String, &'r Value),
    Mark(&'r str, &'r Value),
    Gone(Vec<String>, Option<&'r Value>),
}

struct Difference<'r> {
    at: Vec<String>,
    by: i64,
    put: Option<&'r Value>,
}

/// docs/spec/fields/conflicts.yaml, Tombstone
fn targets(kind: &Kind, rows: &[Edited], own: u32) -> Result<BTreeSet<String>, Error> {
    let names = [own];
    let mut held = BTreeSet::new();
    let mut dropped = BTreeSet::new();
    for edited in rows.iter().filter(|edited| !edited.ops.is_empty()) {
        let address = chunked::named(&edited.address, &names)?;
        let address = address.as_ref().unwrap_or(&edited.address);
        // docs/spec/fields/kinds.yaml, Opaque
        let bare =
            matches!(kind_at(kind, address)?, Kind::List(item) if !matches!(**item, Kind::Map(_)));
        let above = address.iter().filter_map(|key| key.strip_prefix('$'));
        held.extend(above.map(str::to_owned));
        for op in edited.ops.iter().map(unwrapped) {
            if let Op::Drop { items } = op {
                for id in items.ids() {
                    dropped.insert(id.resolved(&names)?.text());
                }
            }
            let (one, other) = match op {
                Op::Set { id, .. } | Op::Move { id, .. } => (Some(id), None),
                Op::Hang { id, parent, .. } => (Some(id), parent.as_ref()),
                Op::Nest { parent, .. } => (parent.as_ref(), None),
                Op::Keyed { item, .. } => (item.as_ref(), None),
                _ => (None, None),
            };
            for id in one.into_iter().chain(other).filter(|_| !bare) {
                held.insert(id.resolved(&names)?.text());
            }
        }
    }
    held.retain(|id| !dropped.contains(id));
    Ok(held)
}

/// docs/spec/fields/log.yaml, Faithful
fn claimed(rows: &[Edited], own: u32) -> Result<(Vec<Claim<'_>>, Vec<Difference<'_>>), Error> {
    let spelled = |id: ItemId| id.resolved(&[own]).map(|id| id.text());
    let (mut claims, mut moved) = (Vec::new(), Vec::new());
    let mut puts = BTreeMap::new();
    let ops = rows
        .iter()
        .flat_map(|edited| edited.ops.iter().map(move |op| (&edited.address, op)));
    for (address, op) in ops {
        match unwrapped(op) {
            Op::Insert { text, .. } => claims.push(Claim::Text(text)),
            Op::Put { items, .. } | Op::Nest { items, .. } => {
                for item in items {
                    puts.insert(spelled(item.id)?, &item.value);
                    claims.push(Claim::Item(&item.value));
                }
            }
            Op::Mark {
                key,
                value: Some(value),
                ..
            } => claims.push(Claim::Mark(key, value)),
            Op::Set {
                key,
                value: Some(value),
                ..
            } => claims.push(Claim::Key(key.clone(), value)),
            Op::Keyed { item, path, edit } => {
                let item = item.map(spelled).transpose()?;
                let at: Vec<String> = address.iter().chain(&item).chain(path).cloned().collect();
                let key = at.last().cloned().unwrap_or_default();
                match edit {
                    Edit::Count(by) | Edit::Over(by, _) if *by != 0 => moved.push(Difference {
                        put: item.and_then(|item| puts.get(&item).copied()),
                        by: *by,
                        at,
                    }),
                    Edit::Assign(value) => claims.push(Claim::Key(key, value)),
                    Edit::Add(value) => claims.push(Claim::Element(key, value)),
                    Edit::Remove(value) => claims.push(Claim::Gone(at, Some(value))),
                    Edit::Unset => claims.push(Claim::Gone(at, None)),
                    // docs/spec/fields/log.yaml, Faithful
                    Edit::Count(_) | Edit::Over(..) | Edit::Reach => {}
                }
            }
            Op::Mark { value: None, .. }
            | Op::Set { value: None, .. }
            | Op::Delete { .. }
            | Op::Drop { .. }
            | Op::Move { .. }
            | Op::Hang { .. }
            | Op::Ahead(_) => {}
        }
    }
    Ok((claims, moved))
}

/// docs/spec/fields/merge.yaml, Last
fn commutes(kind: &Kind, op: &Op) -> bool {
    match unwrapped(op) {
        Op::Insert { .. }
        | Op::Delete { .. }
        | Op::Put { .. }
        | Op::Drop { .. }
        | Op::Nest { .. } => true,
        Op::Keyed { edit, .. } => {
            matches!((kind, edit), (Kind::Count, Edit::Count(_) | Edit::Over(..)))
        }
        Op::Mark { .. } | Op::Move { .. } | Op::Set { .. } | Op::Hang { .. } | Op::Ahead(_) => {
            false
        }
    }
}

/// docs/spec/mutations/revisions.yaml, Patch
fn inverse(op: &Op) -> Option<Op> {
    match op {
        Op::Insert { spans, .. } => Some(Op::Delete {
            spans: spans.clone(),
        }),
        Op::Put { items, .. } | Op::Nest { items, .. } => Some(Op::Drop {
            items: items.iter().map(|item| item.id).collect(),
        }),
        Op::Delete { .. }
        | Op::Drop { .. }
        | Op::Mark { .. }
        | Op::Move { .. }
        | Op::Set { .. }
        | Op::Hang { .. }
        | Op::Keyed { .. }
        | Op::Ahead(_) => None,
    }
}

/// docs/spec/mutations/revisions.yaml, Patch
fn undone(rows: &[Edited]) -> Option<Vec<Edited>> {
    let mut out = Vec::new();
    for edited in rows {
        let ops = edited.ops.iter();
        let ops = ops.filter(|op| !matches!(op, Op::Delete { .. } | Op::Drop { .. }));
        let ops: Vec<Op> = ops.map(inverse).collect::<Option<_>>()?;
        if !ops.is_empty() {
            let address = edited.address.clone();
            out.push(Edited { address, ops });
        }
    }
    Some(out)
}

impl Claim<'_> {
    fn write(&self, out: &mut Bytes) {
        match self {
            Self::Text(text) => {
                out.byte(0);
                Value::String((*text).to_owned()).write(out);
            }
            Self::Item(value) => {
                out.byte(1);
                value.write(out);
            }
            Self::Key(key, value) => {
                out.byte(2);
                out.str(key);
                value.write(out);
            }
            Self::Element(key, value) => {
                out.byte(3);
                out.str(key);
                value.write(out);
            }
            Self::Mark(key, value) => {
                out.byte(4);
                out.str(key);
                value.write(out);
            }
            Self::Gone(at, element) => {
                out.byte(5);
                write_keys(out, at);
                write_value(out, *element);
            }
        }
    }
}

fn write_value(out: &mut Bytes, value: Option<&Value>) {
    out.bool(value.is_some());
    if let Some(value) = value {
        value.write(out);
    }
}

impl Answered<'_> {
    pub(super) fn write(self, out: &mut Bytes) -> Result<(), Error> {
        out.u32(u32::try_from(self.commands).unwrap_or(u32::MAX));
        out.bool(self.commands > 0);
        out.count(self.targets.len());
        for target in &self.targets {
            out.str(target);
        }
        write_each(out, &self.claims, |out, claim| claim.write(out));
        write_each(out, &self.moved, |out, moved| {
            write_keys(out, &moved.at);
            #[expect(
                clippy::cast_precision_loss,
                reason = "docs/spec/runtime/limits/fields.yaml, Counter"
            )]
            out.f64(moved.by as f64);
            write_value(out, moved.put);
        });
        write_edits(out, self.ordered, self.tie)?;
        out.bool(self.undone.is_some());
        self.undone
            .map_or(Ok(()), |undone| write_edits(out, undone, self.tie))
    }
}

impl Query {
    pub(super) fn read(reader: &mut Reader<'_>) -> Result<Self, Error> {
        let kind = kind(reader)?;
        let own = reader.u32()?;
        let tie = reader.u64()?;
        Ok(Self {
            kind,
            own,
            tie,
            rows: edits(reader, tie)?,
        })
    }

    pub(super) fn answer(&self) -> Result<Answered<'_>, Error> {
        let (claims, moved) = claimed(&self.rows, self.own)?;
        let ordered = self.rows.iter().filter_map(|edited| {
            let ops = edited.ops.iter().filter(|op| !commutes(&self.kind, op));
            let ops: Vec<Op> = ops.cloned().collect();
            let address = (!ops.is_empty()).then(|| edited.address.clone())?;
            Some(Edited { address, ops })
        });
        Ok(Answered {
            commands: self.rows.iter().map(|edited| edited.ops.len()).sum(),
            targets: targets(&self.kind, &self.rows, self.own)?,
            claims,
            moved,
            ordered: ordered.collect(),
            undone: undone(&self.rows),
            tie: self.tie,
        })
    }
}
