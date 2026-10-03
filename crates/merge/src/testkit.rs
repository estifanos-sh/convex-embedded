//! Drawn histories authored through [`Author`]: the one place a property test turns a list of
//! steps into group frames, for the Rust laws and, through the native testkit export, for the
//! parity property that hands the same bytes to both engines.
//!
//! Every drawn number is read modulo what the author can reach, so any step list is a history and
//! a shrunk one stays a history. An edit the author refuses (an anchor it no longer holds, a range
//! that is not one run) is skipped rather than failing the draw, and a step whose edits were all
//! skipped authors no group.

use std::sync::Arc;

pub use crate::author::{scalar_bytes, visited};
pub use crate::engine::testkit::*;
pub use crate::identity::{ActorId, EncodedScalarId, IdentityError, IdentityErrorCode};
pub use crate::regions::{Region, RegionStep, Regions, REGION_BASE, REGION_HIDDEN};

use serde::Deserialize;

use crate::{
    decode_group,
    protocol::{
        CanonicalValue, Container, ContainerKind, Group, MarkBoundaryAffinity, ObjectEntry,
        TextMarkAffinity,
    },
    token::PositionAffinity,
    Author, AuthorHistory, ContainerId, ElementId, EncodeError, Engine, GroupHeader, NodeId,
    OperationId, PositionId, ScalarId,
};

/// Edits whose action is at least this are requirements on their target instead.
const REQUIRE: u8 = 224;
const ACTORS: [[u8; 16]; 3] = [[0xaa; 16], [0x99; 16], [0x55; 16]];
const KEYS: [&str; 3] = ["a", "b", "c"];
const MARKS: [&str; 2] = ["bold", "link"];
const FIELDS: [&str; 4] = ["__proto__", "constructor", "prototype", "a"];
/// NaN, negative zero, and both infinities.
const FLOATS: [&str; 4] = [
    "7ff8000000000000",
    "8000000000000000",
    "7ff0000000000000",
    "fff0000000000000",
];
const KINDS: [ContainerKind; 7] = [
    ContainerKind::Cell,
    ContainerKind::Count,
    ContainerKind::Set,
    ContainerKind::Map,
    ContainerKind::Sequence,
    ContainerKind::Text,
    ContainerKind::Tree,
];

/// One edit: which container it targets (0 is the root, then every container the author has
/// seen created, the latest first), what it does there (a requirement on it from `REQUIRE` up),
/// two anchors, and a value.
#[derive(Clone, Copy, Debug, Deserialize)]
pub struct Edit(pub u8, pub u8, pub u8, pub u8, pub u8);

/// One group: its author, the peer whose groups it learns first (itself for none), and its edits.
#[derive(Clone, Debug, Deserialize)]
pub struct Step(pub u8, pub u8, pub Vec<Edit>);

/// What one group made that a later group can name.
enum Made {
    Container(ContainerId, ContainerKind),
    Element(Option<ContainerId>, ElementId),
    Node(Option<ContainerId>, NodeId),
    Run(Option<ContainerId>, Vec<ScalarId>),
    /// A cell, map-key or set contribution a requirement can name as its evidence.
    Contribution(OperationId),
}

struct Writer {
    engine: Engine,
    history: AuthorHistory,
    seen: Vec<bool>,
    counter: u64,
}

/// A field of one root kind, authored group by group by three actors.
pub struct History {
    root: ContainerKind,
    writers: Vec<Writer>,
    groups: Vec<Group>,
    made: Vec<Vec<Made>>,
}

fn engine(root: ContainerKind) -> Engine {
    Engine::new(
        "0",
        &[Container {
            id: String::new(),
            kind: root,
        }],
    )
    .expect("an empty field")
}

/// A plain value from one byte, reaching every canonical kind: the float specials and object keys
/// that name `Object.prototype` members are the spellings a projection must hold as data.
fn value(byte: u8) -> CanonicalValue {
    let rest = byte / 8;
    match byte % 8 {
        0 | 1 => CanonicalValue::Integer {
            value: (rest % 4).to_string(),
        },
        2 => CanonicalValue::String {
            value: KEYS[usize::from(rest) % KEYS.len()].to_owned(),
        },
        3 => CanonicalValue::Boolean {
            value: rest.is_multiple_of(2),
        },
        4 => CanonicalValue::Null,
        5 => CanonicalValue::Float {
            bits: FLOATS[usize::from(rest) % FLOATS.len()].to_owned(),
        },
        6 => CanonicalValue::Object {
            entries: vec![ObjectEntry {
                key: FIELDS[usize::from(rest) % FIELDS.len()].to_owned(),
                value: value(rest / 4),
            }],
        },
        _ => CanonicalValue::Array {
            items: vec![value(rest)],
        },
    }
}

impl History {
    #[must_use]
    pub fn new(root: ContainerKind) -> Self {
        Self {
            root,
            writers: ACTORS
                .iter()
                .map(|_| Writer {
                    engine: engine(root),
                    history: AuthorHistory::from_groups([]),
                    seen: Vec::new(),
                    counter: 0,
                })
                .collect(),
            groups: Vec::new(),
            made: Vec::new(),
        }
    }

    /// The same field scoped to the canonical lineage key `lineage`, which every group it authors
    /// names; a new history's field is unscoped.
    #[must_use]
    pub fn scoped(mut self, lineage: [u8; 32]) -> Self {
        for writer in &mut self.writers {
            writer.engine = writer.engine.clone().scoped(lineage);
        }
        self
    }

    /// Author every step in order: a frame per step, or `None` for a step that authored nothing.
    pub fn author(&mut self, steps: &[Step]) -> Vec<Option<Vec<u8>>> {
        steps.iter().map(|step| self.step(step)).collect()
    }

    fn learn(&mut self, who: usize, index: usize) {
        let writer = &mut self.writers[who];
        if writer.seen.get(index).copied().unwrap_or(false) {
            return;
        }
        writer.seen.resize(writer.seen.len().max(index + 1), false);
        writer.seen[index] = true;
        let group = &self.groups[index];
        writer
            .engine
            .deliver(group)
            .expect("a learned group delivers");
        for operation in &group.operations {
            writer.history.record(operation);
        }
    }

    fn step(&mut self, Step(author, peer, edits): &Step) -> Option<Vec<u8>> {
        let who = usize::from(*author) % ACTORS.len();
        let peer = usize::from(*peer) % ACTORS.len();
        // A peer's seen set is causally closed and a group's dependencies precede it, so learning
        // in index order never delivers a group before its context.
        let known: Vec<usize> = self.writers[peer]
            .seen
            .iter()
            .enumerate()
            .filter_map(|(index, seen)| seen.then_some(index))
            .collect();
        for index in known {
            self.learn(who, index);
        }
        let writer = &self.writers[who];
        let mut group = Author::new(
            GroupHeader {
                actor: ACTORS[who],
                counter: writer.counter,
                epoch: 0,
                context_root: writer.engine.context_root()?,
                lineage: writer.engine.lineage(),
                witness: writer
                    .engine
                    .context_witness(&ACTORS[who])
                    .unwrap_or_default(),
            },
            self.root,
            Arc::new(writer.history.clone()),
        )
        .ok()?;
        let mut made = Vec::new();
        for edit in edits {
            self.edit(who, &mut group, *edit, &mut made).ok();
        }
        let frame = group.finish().ok()?.frame().to_vec();
        let decoded = decode_group(&frame).expect("an authored frame decodes");
        if decoded.operations.is_empty() {
            return None;
        }
        self.writers[who].counter += 1;
        self.groups.push(decoded);
        self.made.push(made);
        self.learn(who, self.groups.len() - 1);
        Some(frame)
    }

    /// Everything `who` can name, from the groups it has learned and the one it is writing.
    fn reachable<'a>(&'a self, who: usize, pending: &'a [Made]) -> impl Iterator<Item = &'a Made> {
        let seen = &self.writers[who].seen;
        self.made
            .iter()
            .enumerate()
            .filter(|(index, _)| seen.get(*index).copied().unwrap_or(false))
            .flat_map(|(_, made)| made.iter())
            .chain(pending)
    }

    fn containers(
        &self,
        who: usize,
        pending: &[Made],
    ) -> Vec<(Option<ContainerId>, ContainerKind)> {
        let mut containers: Vec<_> = self
            .reachable(who, pending)
            .filter_map(|made| match made {
                Made::Container(id, kind) => Some((Some(*id), *kind)),
                _ => None,
            })
            .collect();
        containers.push((None, self.root));
        containers.reverse();
        containers
    }

    fn elements(&self, who: usize, pending: &[Made], at: Option<ContainerId>) -> Vec<ElementId> {
        self.reachable(who, pending)
            .filter_map(|made| match made {
                Made::Element(scope, id) if *scope == at => Some(*id),
                _ => None,
            })
            .collect()
    }

    fn nodes(&self, who: usize, pending: &[Made], at: Option<ContainerId>) -> Vec<NodeId> {
        self.reachable(who, pending)
            .filter_map(|made| match made {
                Made::Node(scope, id) if *scope == at => Some(*id),
                _ => None,
            })
            .collect()
    }

    fn runs(&self, who: usize, pending: &[Made], at: Option<ContainerId>) -> Vec<Vec<ScalarId>> {
        self.reachable(who, pending)
            .filter_map(|made| match made {
                Made::Run(scope, run) if *scope == at => Some(run.clone()),
                _ => None,
            })
            .collect()
    }

    /// A value to write: a plain one, or on a high byte a container of a drawn kind, created and
    /// published by this group.
    fn content(
        group: &mut Author,
        byte: u8,
        made: &mut Vec<Made>,
    ) -> Result<CanonicalValue, EncodeError> {
        if byte < 160 {
            return Ok(value(byte));
        }
        let kind = KINDS[usize::from(byte) % KINDS.len()];
        let id = group.container_create(kind)?;
        made.push(Made::Container(id, kind));
        group.container_value(&id)
    }

    fn edit(
        &self,
        who: usize,
        group: &mut Author,
        Edit(target, action, a, b, byte): Edit,
        made: &mut Vec<Made>,
    ) -> Result<(), EncodeError> {
        let containers = self.containers(who, made);
        let (at, kind) = containers[usize::from(target) % containers.len()];
        if action >= REQUIRE {
            return self.require(who, group, (at, kind), (a, b, byte), made);
        }
        let scope = at.as_ref();
        match kind {
            ContainerKind::Cell => {
                let value = Self::content(group, byte, made)?;
                made.push(Made::Contribution(group.cell_assign(scope, value)?));
            }
            ContainerKind::Count => {
                group.count_add(scope, (i64::from(byte % 7) - 3).to_string())?;
            }
            ContainerKind::Set => {
                if action % 2 == 0 {
                    made.push(Made::Contribution(group.set_add(scope, value(byte))?));
                } else {
                    group.set_retract(scope, value(byte))?;
                }
            }
            ContainerKind::Map => {
                let key = KEYS[usize::from(a) % KEYS.len()];
                if action % 2 == 0 {
                    let value = Self::content(group, byte, made)?;
                    made.push(Made::Contribution(group.map_assign(scope, key, value)?));
                } else {
                    group.map_retract(scope, key)?;
                }
            }
            ContainerKind::Sequence => self.sequence(who, group, at, (action, a, b, byte), made)?,
            ContainerKind::Text => self.text(who, group, at, (action, a, b, byte), made)?,
            ContainerKind::Tree => self.tree(who, group, at, (action, a, b, byte), made)?,
        }
        Ok(())
    }

    /// A requirement on the target: its slot must hold the drawn evidence, or nothing, when the
    /// group is admitted.
    fn require(
        &self,
        who: usize,
        group: &mut Author,
        (at, kind): (Option<ContainerId>, ContainerKind),
        (a, b, byte): (u8, u8, u8),
        made: &[Made],
    ) -> Result<(), EncodeError> {
        let scope = at.as_ref();
        let pick = |count: usize| (count > 0 && b % 2 == 1).then(|| usize::from(b / 2) % count);
        let contributions: Vec<OperationId> = self
            .reachable(who, made)
            .filter_map(|made| match made {
                Made::Contribution(id) => Some(*id),
                _ => None,
            })
            .collect();
        let evidence = pick(contributions.len()).map(|index| &contributions[index]);
        match kind {
            ContainerKind::Cell => group.cell_require(scope, evidence),
            ContainerKind::Map => {
                group.map_require(scope, KEYS[usize::from(a) % KEYS.len()], evidence)
            }
            ContainerKind::Set => group.set_require(scope, value(byte), evidence),
            ContainerKind::Sequence => {
                let elements = self.elements(who, made, at);
                let element = elements
                    .get(usize::from(a) % elements.len().max(1))
                    .ok_or(EncodeError::InvalidReference)?;
                let evidence =
                    (b % 2 == 1).then(|| PositionId::from_operation(*element.operation()));
                group.sequence_require(scope, element, evidence.as_ref())
            }
            ContainerKind::Tree => {
                let nodes = self.nodes(who, made, at);
                let node = nodes
                    .get(usize::from(a) % nodes.len().max(1))
                    .ok_or(EncodeError::InvalidReference)?;
                let evidence = (b % 2 == 1).then(|| PositionId::from_operation(*node.operation()));
                group.tree_require(scope, node, evidence.as_ref())
            }
            ContainerKind::Count | ContainerKind::Text => Err(EncodeError::InvalidReference),
        }
    }

    fn sequence(
        &self,
        who: usize,
        group: &mut Author,
        at: Option<ContainerId>,
        (action, a, b, byte): (u8, u8, u8, u8),
        made: &mut Vec<Made>,
    ) -> Result<(), EncodeError> {
        let scope = at.as_ref();
        let pick = |count: usize, byte: u8| (count > 0).then(|| usize::from(byte) % count);
        let elements = self.elements(who, made, at);
        let position = |group: &mut Author, index: u8| {
            group
                .position_capture(scope, None, u64::from(index), PositionAffinity::Left)
                .or_else(|_| group.position_capture(scope, None, 0, PositionAffinity::Left))
        };
        match (action % 3, pick(elements.len(), b)) {
            (1, Some(element)) => {
                let position = position(group, a)?;
                group.sequence_move_at(scope, &elements[element], &position)?;
            }
            (2, Some(element)) => {
                group.sequence_retract(scope, &elements[element])?;
            }
            _ => {
                let position = position(group, a)?;
                let value = Self::content(group, byte, made)?;
                let element = group.sequence_insert_at(scope, &position, value)?;
                made.push(Made::Element(at, element));
            }
        }
        Ok(())
    }

    fn text(
        &self,
        who: usize,
        group: &mut Author,
        at: Option<ContainerId>,
        (action, a, b, byte): (u8, u8, u8, u8),
        made: &mut Vec<Made>,
    ) -> Result<(), EncodeError> {
        let scope = at.as_ref();
        let pick = |count: usize, byte: u8| (count > 0).then(|| usize::from(byte) % count);
        let runs = self.runs(who, made, at);
        let run = pick(runs.len(), b).map(|run| {
            let run = &runs[run];
            let start = usize::from(a) % run.len();
            let end = (start + 1 + usize::from(byte) % run.len()).min(run.len());
            run[start..end].to_vec()
        });
        let affinity = TextMarkAffinity {
            start: if byte % 2 == 0 {
                MarkBoundaryAffinity::Fixed
            } else {
                MarkBoundaryAffinity::Expand
            },
            end: if byte / 2 % 2 == 0 {
                MarkBoundaryAffinity::Fixed
            } else {
                MarkBoundaryAffinity::Expand
            },
        };
        let key = MARKS[usize::from(byte / 4) % MARKS.len()];
        match (action % 4, run) {
            (1, Some(run)) => {
                group.text_retract(scope, &run)?;
            }
            (2, Some(run)) => {
                group.text_mark_assign(scope, &run, key, value(byte / 8), affinity)?;
            }
            (3, Some(run)) => {
                group.text_mark_retract(scope, &run, key, affinity)?;
            }
            (_, run) => {
                let after = run.as_ref().and_then(|run| run.last());
                let text: String = (0..=byte % 3)
                    .map(|offset| char::from(b'a' + (byte / 3 + offset) % 26))
                    .collect();
                let inserted = group.text_insert(scope, after, text)?;
                made.push(Made::Run(at, inserted.scalars));
            }
        }
        Ok(())
    }

    fn tree(
        &self,
        who: usize,
        group: &mut Author,
        at: Option<ContainerId>,
        (action, a, b, byte): (u8, u8, u8, u8),
        made: &mut Vec<Made>,
    ) -> Result<(), EncodeError> {
        let scope = at.as_ref();
        let pick = |count: usize, byte: u8| (count > 0).then(|| usize::from(byte) % count);
        let nodes = self.nodes(who, made, at);
        let parent = pick(nodes.len() + 1, a)
            .and_then(|index| index.checked_sub(1))
            .map(|index| nodes[index]);
        match (action % 3, pick(nodes.len(), b)) {
            (1, Some(node)) => {
                let position = group
                    .position_capture(
                        scope,
                        parent.as_ref(),
                        u64::from(byte % 4),
                        PositionAffinity::Left,
                    )
                    .or_else(|_| {
                        group.position_capture(scope, parent.as_ref(), 0, PositionAffinity::Left)
                    })?;
                group.tree_move_at(scope, &nodes[node], &position)?;
            }
            (2, Some(node)) => {
                group.tree_retract(scope, &nodes[node])?;
            }
            (_, sibling) => {
                let value = Self::content(group, byte, made)?;
                let after = sibling.map(|index| nodes[index]);
                let node = group
                    .tree_insert(scope, parent.as_ref(), after.as_ref(), value.clone())
                    .or_else(|_| group.tree_insert(scope, parent.as_ref(), None, value))?;
                made.push(Made::Node(at, node));
            }
        }
        Ok(())
    }
}
