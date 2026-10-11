//! A device's write of one collaborative field, compiled into the plan its group authors: the
//! value the mutation wrote, diffed against the field as the engine holds it, by each kind's law.
//!
//! The deployment compiles the same write in TypeScript (`packages/embedded/src/merge/nested.ts`,
//! `diff.ts`, `myers.ts`, `patch.ts`) and refuses a carried group that is not byte for byte the one
//! it compiles, so this is a line-by-line port of those files: the same commands in the same order,
//! the same keys in the same (UTF-16) order, the same hunks, moves and mark runs. A change to the
//! law changes both.

use std::collections::{HashMap, HashSet};

use merge::engine::Engine;
use merge::protocol::{Address, CanonicalValue, ContainerKind};
use merge::token::IdentityKind;
use merge::{NodeId, OperationId};
use rustc_hash::{FxHashMap, FxHashSet};
use value::{Object, Value};

use super::commands::{
    Affinity, Anchor, Boundary, Command, Entry, Item, Kind, Output, Reference, Run, Target, Token,
};
use crate::error::StorageError;

/// Comparisons a window's diff may spend per scalar it holds before it is one hunk.
const DIFF_WORK: usize = 16;

/// How a document's value is written, key by key (`merge/shape.ts`).
#[derive(Debug)]
pub(crate) enum Shape {
    Value,
    Text { marks: bool },
    Count,
    Set,
    Cell,
    Map(HashMap<String, Shape>),
    List(Box<Shape>),
    Tree(Box<Shape>),
}

impl Shape {
    /// The shape a field's metadata carries; a document with none is a map of plain values.
    pub(crate) fn document(declared: Option<&Value>) -> Self {
        declared
            .and_then(Self::decode)
            .filter(|shape| matches!(shape, Self::Map(_)))
            .unwrap_or_else(|| Self::Map(HashMap::new()))
    }

    fn decode(value: &Value) -> Option<Self> {
        Some(match value.get("kind")?.as_str()? {
            "value" => Self::Value,
            "text" => Self::Text {
                marks: value.get("marks").and_then(Value::as_bool) == Some(true),
            },
            "count" => Self::Count,
            "set" => Self::Set,
            "cell" => Self::Cell,
            "map" => Self::Map(
                value
                    .get("keys")?
                    .as_object()?
                    .iter()
                    .filter_map(|(key, shape)| Some((key.to_owned(), Self::decode(shape)?)))
                    .collect(),
            ),
            "list" => Self::List(Box::new(Self::decode(value.get("item")?)?)),
            "tree" => Self::Tree(Box::new(Self::decode(value.get("item")?)?)),
            _ => return None,
        })
    }

    /// The container kind a nested shape is held as; `None` for a plain value.
    const fn container(&self) -> Option<ContainerKind> {
        Some(match self {
            Self::Value => return None,
            Self::Text { .. } => ContainerKind::Text,
            Self::Count => ContainerKind::Count,
            Self::Set => ContainerKind::Set,
            Self::Cell => ContainerKind::Cell,
            Self::Map(_) => ContainerKind::Map,
            Self::List(_) => ContainerKind::Sequence,
            Self::Tree(_) => ContainerKind::Tree,
        })
    }

    /// The value a fresh container of this shape holds before it is filled.
    fn empty(&self) -> Value {
        match self {
            Self::Text { marks: true } => Value::Object(Object::from([
                ("text", Value::String(String::new())),
                ("marks", Value::Array(Vec::new())),
            ])),
            Self::Text { marks: false } => Value::String(String::new()),
            Self::Count => Value::Float64(0.0),
            Self::Set | Self::List(_) | Self::Tree(_) => Value::Array(Vec::new()),
            Self::Cell | Self::Value => Value::Null,
            Self::Map(_) => Value::Object(Object::new()),
        }
    }
}

/// A container a write names: the root, one the base holds, or one this plan created.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Held {
    Root,
    Base(OperationId),
    Slot(u32),
}

#[derive(Clone, Copy, Debug)]
struct Ref {
    at: Held,
    kind: ContainerKind,
}

/// An element, node, position or text write: one the base holds, or one this plan authored.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Id {
    Base(OperationId),
    Slot(u32),
}

/// One scalar of a text: the insertion that wrote it and its offset there.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct Scalar {
    operation: Id,
    offset: u32,
}

#[derive(Clone, Copy, Debug)]
struct ScalarRun {
    scalar: Scalar,
    count: u32,
}

/// A list element of the base, keyed by the `_id` it renders.
#[derive(Clone, Copy, Debug)]
struct BaseElement {
    element: Id,
    position: Id,
    item: Option<Ref>,
}

#[derive(Clone, Debug)]
struct BaseNode {
    node: Id,
    parent: Option<String>,
    position: Id,
    item: Option<Ref>,
}

/// Where an insertion or move lands among its siblings.
#[derive(Clone, Copy, Debug)]
enum At {
    Start,
    After(Id),
}

pub(crate) use crate::types::PathStep as Step;

/// A compiled write: its plan's commands, and the slot and place in the written value of each
/// list item and tree node it inserts, whose `_id` the group assigns.
pub(crate) struct Compiled {
    pub(crate) commands: Vec<Command>,
    pub(crate) inserted: Vec<(u32, Vec<Step>)>,
}

/// One field's write compiled against the engine that holds its base.
pub(crate) struct Writer<'a> {
    engine: &'a Engine,
    scope: merge::checkpoint::CausalScope,
    commands: Vec<Command>,
    /// Where in the written value the compile stands.
    path: Vec<Step>,
    inserted: Vec<(u32, Vec<Step>)>,
}

impl<'a> Writer<'a> {
    pub(crate) const fn new(engine: &'a Engine, scope: merge::checkpoint::CausalScope) -> Self {
        Self {
            engine,
            scope,
            commands: Vec::new(),
            path: Vec::new(),
            inserted: Vec::new(),
        }
    }

    /// The plan's commands, none when the write changes nothing, and each insertion in the order
    /// of its place in the written value.
    pub(crate) fn finish(mut self) -> Compiled {
        self.inserted.sort_by(|left, right| left.1.cmp(&right.1));
        Compiled {
            commands: self.commands,
            inserted: self.inserted,
        }
    }

    /// A document written from `before` to `after`, key by key as `shape` declares.
    pub(crate) fn document(
        &mut self,
        shape: &Shape,
        before: &Value,
        after: &Value,
    ) -> Result<(), StorageError> {
        let Shape::Map(keys) = shape else {
            return Err(invalid("A document field's shape is a map."));
        };
        let root = Ref {
            at: Held::Root,
            kind: ContainerKind::Map,
        };
        self.map(
            root,
            keys,
            object(Some(before))?,
            object(Some(after))?,
            false,
        )
    }

    /// A rich text field's write: its root text's characters, then its marks.
    pub(crate) fn rich_text(&mut self, before: &Value, after: &Value) -> Result<(), StorageError> {
        let root = Ref {
            at: Held::Root,
            kind: ContainerKind::Text,
        };
        self.text(root, Some(before), Some(after), true)
    }

    /// A plain text, count or set field's write.
    pub(crate) fn field(
        &mut self,
        kind: ContainerKind,
        before: &Value,
        after: &Value,
    ) -> Result<(), StorageError> {
        let root = Ref {
            at: Held::Root,
            kind,
        };
        match kind {
            ContainerKind::Text => self.text(root, Some(before), Some(after), false),
            ContainerKind::Count => self.count(root, Some(before), Some(after)),
            ContainerKind::Set => self.set(root, Some(before), Some(after)),
            _ => Err(invalid(
                "A collaborative field is a text, count, set or document.",
            )),
        }
    }

    fn push(&mut self, command: Command) -> Result<u32, StorageError> {
        if self.commands.len() >= value::Limits::GROUP_COMMANDS {
            return Err(invalid(format!(
                "A mutation edits one field with at most {} commands",
                value::Limits::GROUP_COMMANDS
            )));
        }
        self.commands.push(command);
        u32::try_from(self.commands.len() - 1).map_err(|_| invalid("plan slot overflow"))
    }

    fn token(&self, kind: IdentityKind, operation: &OperationId) -> Result<Token, StorageError> {
        let token = super::identity_token(self.scope, kind, operation)?;
        Ok(Token {
            bytes: token.bytes,
            key: token.key,
        })
    }

    fn target(&self, held: Ref) -> Result<Target, StorageError> {
        Ok(match held.at {
            Held::Root => Target::Root,
            Held::Slot(slot) => Target::Slot { slot },
            Held::Base(operation) => Target::External {
                token: self.token(IdentityKind::Container, &operation)?,
            },
        })
    }

    fn reference(
        &self,
        id: Id,
        kind: IdentityKind,
        output: Output,
    ) -> Result<Reference, StorageError> {
        Ok(match id {
            Id::Slot(slot) => Reference::Slot { slot, output },
            Id::Base(operation) => Reference::External {
                token: self.token(kind, &operation)?,
            },
        })
    }

    fn anchor(&self, at: At, kind: IdentityKind) -> Result<Anchor, StorageError> {
        Ok(match at {
            At::Start => Anchor::Start,
            At::After(position) => Anchor::After {
                r#ref: self.reference(position, kind, Output::Position)?,
            },
        })
    }

    fn scalar(&self, scalar: Scalar) -> Result<Reference, StorageError> {
        Ok(match scalar.operation {
            Id::Slot(slot) => Reference::Scalar {
                slot,
                offset: scalar.offset,
            },
            Id::Base(operation) => Reference::ExternalScalar {
                operation: self.token(IdentityKind::Operation, &operation)?,
                offset: scalar.offset,
            },
        })
    }

    fn runs(&self, runs: &[ScalarRun]) -> Result<Vec<Run>, StorageError> {
        runs.iter()
            .map(|run| {
                Ok(Run {
                    r#ref: self.scalar(run.scalar)?,
                    count: run.count,
                })
            })
            .collect()
    }

    /// A plain value as the plan carries it.
    fn item(value: &Value) -> Item {
        match value {
            Value::Null | Value::CommitTs => Item::Null,
            Value::Boolean(value) => Item::Boolean { value: *value },
            Value::String(value) => Item::String {
                value: value.clone(),
            },
            Value::Int64(value) => Item::Integer { value: *value },
            Value::Float64(value) => Item::Float { value: *value },
            Value::Bytes(value) => Item::Bytes {
                value: value.clone(),
            },
            Value::Array(items) => Item::Array {
                items: items.iter().map(Self::item).collect(),
            },
            Value::Object(entries) => Item::Object {
                entries: entries
                    .iter()
                    .map(|(key, value)| Entry {
                        key: key.to_owned(),
                        value: Self::item(value),
                    })
                    .collect(),
            },
        }
    }

    fn container_item(&self, created: Ref) -> Result<Item, StorageError> {
        Ok(Item::Container {
            kind: kind(created.kind),
            r#ref: match created.at {
                Held::Slot(slot) => Reference::Slot {
                    slot,
                    output: Output::Container,
                },
                Held::Base(operation) => Reference::External {
                    token: self.token(IdentityKind::Container, &operation)?,
                },
                Held::Root => return Err(invalid("The root is not a plan reference")),
            },
        })
    }

    // The base, as the engine holds it.

    fn address(held: Ref) -> Option<Address> {
        match held.at {
            Held::Root => Some(Address::Root),
            Held::Base(operation) => Some(Address::Created(operation)),
            Held::Slot(_) => None,
        }
    }

    /// A container a read value names.
    fn base_ref(value: &CanonicalValue) -> Option<Ref> {
        match value {
            CanonicalValue::Container { container_id, kind } => Some(Ref {
                at: Held::Base(*container_id),
                kind: *kind,
            }),
            _ => None,
        }
    }

    fn containers(&self, target: Ref) -> Result<HashMap<String, Ref>, StorageError> {
        let Some(address) = Self::address(target) else {
            return Ok(HashMap::new());
        };
        let materialized = self.engine.materialized();
        let (length, _) = materialized
            .map_page(address, 0, 0)
            .ok_or_else(|| read_error("map is not active"))?;
        let (_, entries) = materialized
            .map_page(address, 0, length)
            .ok_or_else(|| read_error("map is not active"))?;
        Ok(entries
            .iter()
            .filter_map(|entry| Some((entry.key.clone(), Self::base_ref(&entry.value)?)))
            .collect())
    }

    fn elements(&self, target: Ref) -> Result<Vec<(String, BaseElement)>, StorageError> {
        let Some(address) = Self::address(target) else {
            return Ok(Vec::new());
        };
        let materialized = self.engine.materialized();
        let (length, _) = materialized
            .sequence_page(address, 0, 0)
            .ok_or_else(|| read_error("sequence is not active"))?;
        let (_, entries) = materialized
            .sequence_page(address, 0, length)
            .ok_or_else(|| read_error("sequence is not active"))?;
        Ok(entries
            .iter()
            .map(|entry| {
                let element = *entry.element_id.operation();
                (
                    merge::item_id(&element),
                    BaseElement {
                        element: Id::Base(element),
                        position: Id::Base(*entry.position_id.operation()),
                        item: Self::base_ref(&entry.value)
                            .filter(|item| item.kind == ContainerKind::Map),
                    },
                )
            })
            .collect())
    }

    /// The tree's nodes, a parent's children after it, as a level-by-level walk reads them.
    fn nodes(&self, target: Ref) -> Result<Vec<(String, BaseNode)>, StorageError> {
        let Some(address) = Self::address(target) else {
            return Ok(Vec::new());
        };
        let view = self
            .engine
            .materialized()
            .tree_read(address)
            .ok_or_else(|| read_error("tree is not active"))?;
        let mut found = Vec::new();
        let mut parents: Vec<(Option<String>, Option<NodeId>)> = vec![(None, None)];
        let mut next = 0;
        while let Some((parent, node)) = parents.get(next).cloned() {
            next += 1;
            for entry in view.list(node, 0) {
                let operation = *entry.node_id.operation();
                let id = merge::item_id(&operation);
                found.push((
                    id.clone(),
                    BaseNode {
                        node: Id::Base(operation),
                        parent: parent.clone(),
                        position: Id::Base(*entry.position_id.operation()),
                        item: Self::base_ref(&entry.value)
                            .filter(|item| item.kind == ContainerKind::Map),
                    },
                ));
                parents.push((Some(id), Some(entry.node_id)));
            }
        }
        Ok(found)
    }

    fn locate(
        &self,
        target: Ref,
        indexes: impl IntoIterator<Item = usize>,
    ) -> Result<HashMap<usize, Scalar>, StorageError> {
        let mut found = HashMap::new();
        let Some(address) = Self::address(target) else {
            return Ok(found);
        };
        let materialized = self.engine.materialized();
        for index in indexes {
            let scalar = materialized
                .text_scalar_at(address, index)
                .ok_or_else(|| read_error("text is not active"))?;
            if let Some(scalar) = scalar {
                found.insert(
                    index,
                    Scalar {
                        operation: Id::Base(scalar.scalar_id.operation_id),
                        offset: u32::from(scalar.scalar_id.scalar_offset),
                    },
                );
            }
        }
        Ok(found)
    }

    fn carried(
        &self,
        target: Ref,
        indexes: &[usize],
    ) -> Result<HashMap<usize, HashSet<String>>, StorageError> {
        let mut found = HashMap::new();
        if indexes.is_empty() {
            return Ok(found);
        }
        let address = Self::address(target).ok_or_else(|| read_error("text is not active"))?;
        let materialized = self.engine.materialized();
        for &index in indexes {
            let keys = materialized
                .text_carried(address, index)
                .ok_or_else(|| read_error("text is not active"))?;
            found.insert(index, keys.into_iter().collect());
        }
        Ok(found)
    }

    // The laws, as `merge/nested.ts` writes them.

    fn map(
        &mut self,
        target: Ref,
        shape: &HashMap<String, Shape>,
        before: &Object,
        after: &Object,
        fresh: bool,
    ) -> Result<(), StorageError> {
        // Read only once a key the shape types as a container needs it: a map of plain values
        // never reads its base.
        let mut containers: Option<HashMap<String, Ref>> = fresh.then(HashMap::new);
        let mut keys: Vec<&str> = before.keys().chain(after.keys()).collect();
        keys.sort_by(|left, right| compare_text(left, right));
        keys.dedup();
        for key in keys {
            if key == "_id" && target.at != Held::Root {
                continue;
            }
            let nested = shape.get(key).unwrap_or(&Shape::Value);
            let had = before.get(key);
            let Some(value) = after.get(key) else {
                if had.is_some() {
                    let target = self.target(target)?;
                    self.push(Command::MapRetract {
                        target,
                        key: key.to_owned(),
                    })?;
                }
                continue;
            };
            let Some(kind) = nested.container() else {
                if had.is_none_or(|had| !same(had, value)) {
                    let target = self.target(target)?;
                    self.push(Command::MapAssign {
                        target,
                        key: key.to_owned(),
                        value: Self::item(value),
                    })?;
                }
                continue;
            };
            if containers.is_none() {
                containers = Some(self.containers(target)?);
            }
            let held = containers
                .as_ref()
                .and_then(|containers| containers.get(key).copied())
                .filter(|held| held.kind == kind);
            self.path.push(Step::Key(key.to_owned()));
            if let Some(held) = held {
                self.container(held, nested, had, Some(value), false)?;
                self.path.pop();
                continue;
            }
            let created = self.create(nested, value)?;
            self.path.pop();
            let item = self.container_item(created)?;
            let target = self.target(target)?;
            self.push(Command::MapAssign {
                target,
                key: key.to_owned(),
                value: item,
            })?;
        }
        Ok(())
    }

    /// A new container of `shape`'s kind, filled with `value` in this group.
    fn create(&mut self, shape: &Shape, value: &Value) -> Result<Ref, StorageError> {
        let container = shape
            .container()
            .ok_or_else(|| invalid("A plain value is no container"))?;
        let slot = self.push(Command::ContainerCreate {
            kind: kind(container),
        })?;
        let created = Ref {
            at: Held::Slot(slot),
            kind: container,
        };
        self.container(created, shape, Some(&shape.empty()), Some(value), true)?;
        Ok(created)
    }

    fn container(
        &mut self,
        held: Ref,
        shape: &Shape,
        before: Option<&Value>,
        after: Option<&Value>,
        fresh: bool,
    ) -> Result<(), StorageError> {
        match shape {
            Shape::Text { marks } => self.text(held, before, after, *marks),
            Shape::Count => self.count(held, before, after),
            Shape::Set => self.set(held, before, after),
            Shape::Cell => {
                let after = after.unwrap_or(&Value::Null);
                if fresh || !same(before.unwrap_or(&Value::Null), after) {
                    let target = self.target(held)?;
                    self.push(Command::CellAssign {
                        target,
                        value: Self::item(after),
                    })?;
                }
                Ok(())
            }
            Shape::Map(keys) => self.map(held, keys, object(before)?, object(after)?, fresh),
            Shape::List(item) => match item.as_ref() {
                Shape::Map(keys) => self.list(held, keys, before, after, fresh),
                _ => self.values(held, before, after, fresh),
            },
            Shape::Tree(item) => match item.as_ref() {
                Shape::Map(keys) => self.tree(held, keys, before, after, fresh),
                _ => Err(invalid("A tree's item is a map.")),
            },
            Shape::Value => Err(invalid("A plain value is no container")),
        }
    }

    fn count(
        &mut self,
        held: Ref,
        before: Option<&Value>,
        after: Option<&Value>,
    ) -> Result<(), StorageError> {
        let (Some(from), Some(to)) = (before.and_then(integer), after.and_then(integer)) else {
            return Err(invalid("A count field is written as an integer."));
        };
        let mut delta = to;
        delta.subtract(&from);
        if delta == merge::integer::Integer::default() {
            return Ok(());
        }
        let delta = delta
            .encode()
            .filter(|delta| delta.len() <= 33)
            .ok_or_else(|| invalid("Count delta must fit a 256-bit magnitude"))?;
        let target = self.target(held)?;
        self.push(Command::CountAdd { target, delta })?;
        Ok(())
    }

    fn set(
        &mut self,
        held: Ref,
        before: Option<&Value>,
        after: Option<&Value>,
    ) -> Result<(), StorageError> {
        let before = members(before, "base")?;
        let after = members(after, "written")?;
        let mut changes: Vec<(Vec<u8>, bool, &Value)> = Vec::new();
        for (key, value) in &before.0 {
            if !after.1.contains_key(key) {
                changes.push((key.clone(), false, value));
            }
        }
        for (key, value) in &after.0 {
            if !before.1.contains_key(key) {
                changes.push((key.clone(), true, value));
            }
        }
        changes.sort_by(|left, right| left.0.cmp(&right.0));
        for (_, add, value) in changes {
            let target = self.target(held)?;
            let value = Self::item(value);
            self.push(if add {
                Command::SetAdd { target, value }
            } else {
                Command::SetRetract { target, value }
            })?;
        }
        Ok(())
    }

    /// A text's characters by the text law, then, for a rich text, each mark whose value on a
    /// character changed (`Nested.#text`).
    #[expect(clippy::too_many_lines, reason = "one port of one law")]
    fn text(
        &mut self,
        held: Ref,
        before: Option<&Value>,
        after: Option<&Value>,
        marked: bool,
    ) -> Result<(), StorageError> {
        let (base_text, base_marks) = if marked {
            rich(before)?
        } else {
            (string(before, "base")?, Vec::new())
        };
        let (written_text, written_marks) = if marked {
            rich(after)?
        } else {
            (string(after, "written")?, Vec::new())
        };
        let mut pieces: Vec<Piece> = Vec::new();
        let mut kept = 0;
        let mut at = 0;
        let diff = text_diff(base_text, written_text);
        let located = self.locate(held, patch_indexes(&diff))?;
        let keep = |pieces: &mut Vec<Piece>, at: &mut usize, kept: usize, until: usize| {
            if until <= kept {
                return;
            }
            pieces.push(Piece {
                at: *at,
                length: until - kept,
                source: Source::Base(kept),
            });
            *at += until - kept;
        };
        for splice in &diff {
            if marked {
                keep(&mut pieces, &mut at, kept, splice.index);
            }
            if splice.remove > 0 {
                let mut scalars = Vec::new();
                for index in splice.index..splice.index + splice.remove {
                    run_of(&mut scalars, scalar_at(&located, index)?);
                }
                let target = self.target(held)?;
                let scalars = self.runs(&scalars)?;
                self.push(Command::TextRetract { target, scalars })?;
            }
            kept = splice.index + splice.remove;
            if splice.insert.is_empty() {
                continue;
            }
            let anchor = if splice.index == 0 {
                Anchor::Start
            } else {
                Anchor::After {
                    r#ref: self.scalar(scalar_at(&located, splice.index - 1)?)?,
                }
            };
            let target = self.target(held)?;
            let slot = self.push(Command::TextInsert {
                target,
                anchor,
                text: splice.insert.clone(),
            })?;
            if !marked {
                continue;
            }
            let length = splice.insert.chars().count();
            pieces.push(Piece {
                at,
                length,
                source: Source::Inserted {
                    slot,
                    anchor: splice.index,
                },
            });
            at += length;
        }
        if !marked {
            return Ok(());
        }
        keep(&mut pieces, &mut at, kept, base_text.chars().count());
        let had = spans(&base_marks);
        let has = spans(&written_marks);
        let valued: HashMap<Vec<u8>, &Value> = written_marks
            .iter()
            .map(|mark| (value_key(mark.value), mark.value))
            .collect();
        let mut insertions: Vec<usize> = Vec::new();
        for piece in &pieces {
            if let Source::Inserted { anchor, .. } = piece.source {
                if anchor > 0 && !insertions.contains(&anchor) {
                    insertions.push(anchor);
                }
            }
        }
        let carried = self.carried(held, &insertions)?;
        let mut keys: Vec<&str> = had
            .keys()
            .chain(has.keys())
            .map(String::as_str)
            .chain(carried.values().flatten().map(String::as_str))
            .collect();
        keys.sort_by(|left, right| compare_text(left, right));
        keys.dedup();
        let empty: Vec<Span> = Vec::new();
        let mut changes: Vec<(&str, Vec<(Cut, Piece)>)> = Vec::new();
        for &key in &keys {
            let after = has.get(key).unwrap_or(&empty);
            let before = had.get(key).unwrap_or(&empty);
            let mut found = Vec::new();
            for piece in &pieces {
                let end = piece.at + piece.length;
                match piece.source {
                    Source::Base(base) => {
                        let shift = isize_of(piece.at) - isize_of(base);
                        for cut in cuts(piece.at, end, after, before, shift) {
                            if cut.wanted != cut.had {
                                found.push((cut, *piece));
                            }
                        }
                    }
                    Source::Inserted { anchor, .. } => {
                        let inherits = carried.get(&anchor).is_some_and(|keys| keys.contains(key));
                        for cut in cuts(piece.at, end, after, &empty, 0) {
                            if cut.wanted.is_some() || inherits {
                                found.push((cut, *piece));
                            }
                        }
                    }
                }
            }
            changes.push((key, found));
        }
        let mut remarked: Vec<usize> = Vec::new();
        let mut seen: HashSet<usize> = HashSet::new();
        for (_, found) in &changes {
            for (cut, piece) in found {
                if let Source::Base(base) = piece.source {
                    for index in cut.from..cut.to {
                        let at = base + index - piece.at;
                        if seen.insert(at) {
                            remarked.push(at);
                        }
                    }
                }
            }
        }
        let marking = self.locate(held, remarked)?;
        let affinity = Affinity {
            start: Boundary::Fixed,
            end: Boundary::Fixed,
        };
        for (key, found) in changes {
            let mut open: Option<(Option<Vec<u8>>, Vec<ScalarRun>)> = None;
            let mut reached: Option<usize> = None;
            for (cut, piece) in found {
                if reached != Some(cut.from)
                    || open.as_ref().is_some_and(|(value, _)| *value != cut.wanted)
                {
                    self.flush(held, key, open.take(), &valued, &affinity)?;
                }
                let (_, scalars) = open.get_or_insert_with(|| (cut.wanted.clone(), Vec::new()));
                for index in cut.from..cut.to {
                    let scalar = match piece.source {
                        Source::Base(base) => scalar_at(&marking, base + index - piece.at)?,
                        Source::Inserted { slot, .. } => Scalar {
                            operation: Id::Slot(slot),
                            offset: u32::try_from(index - piece.at)
                                .map_err(|_| invalid("Invalid planned scalar selector"))?,
                        },
                    };
                    run_of(scalars, scalar);
                }
                reached = Some(cut.to);
            }
            self.flush(held, key, open.take(), &valued, &affinity)?;
        }
        Ok(())
    }

    fn flush(
        &mut self,
        held: Ref,
        key: &str,
        open: Option<(Option<Vec<u8>>, Vec<ScalarRun>)>,
        valued: &HashMap<Vec<u8>, &Value>,
        affinity: &Affinity,
    ) -> Result<(), StorageError> {
        let Some((value, scalars)) = open else {
            return Ok(());
        };
        let target = self.target(held)?;
        let scalars = self.runs(&scalars)?;
        self.push(match value {
            None => Command::TextMarkRetract {
                target,
                scalars,
                key: key.to_owned(),
                affinity: affinity.clone(),
            },
            Some(value) => Command::TextMarkAssign {
                target,
                scalars,
                key: key.to_owned(),
                value: Self::item(valued.get(&value).copied().unwrap_or(&Value::Null)),
                affinity: affinity.clone(),
            },
        })?;
        Ok(())
    }

    /// A list of plain values, each its own identity (`Nested.#values`).
    fn values(
        &mut self,
        target: Ref,
        before: Option<&Value>,
        after: Option<&Value>,
        fresh: bool,
    ) -> Result<(), StorageError> {
        let held: Vec<BaseElement> = if fresh {
            Vec::new()
        } else {
            self.elements(target)?
                .into_iter()
                .map(|(_, element)| element)
                .collect()
        };
        let base = occurrences(array(before)?);
        let written = array(after)?;
        let keys = occurrences(written);
        let kept: HashSet<&(Vec<u8>, usize)> = keys.iter().collect();
        let mut elements: Vec<((Vec<u8>, usize), BaseElement)> = Vec::new();
        let mut known: HashMap<(Vec<u8>, usize), usize> = HashMap::new();
        for (index, key) in base.into_iter().enumerate() {
            // Each key names one occurrence, so no two base elements share one.
            if let Some(element) = held.get(index) {
                known.insert(key.clone(), elements.len());
                elements.push((key, *element));
            }
        }
        for (key, element) in &elements {
            if !kept.contains(key) {
                let target = self.target(target)?;
                let element =
                    self.reference(element.element, IdentityKind::Element, Output::Element)?;
                self.push(Command::SequenceRetract { target, element })?;
            }
        }
        let stays = stable(
            &keys
                .iter()
                .filter_map(|key| known.get(key).copied())
                .collect::<Vec<_>>(),
        );
        let mut at = At::Start;
        let mut rank = 0;
        for (index, key) in keys.iter().enumerate() {
            match known.get(key).map(|&at| elements[at].1) {
                None => {
                    let anchor = self.anchor(at, IdentityKind::Position)?;
                    let target = self.target(target)?;
                    let slot = self.push(Command::SequenceInsert {
                        target,
                        anchor,
                        value: Self::item(written.get(index).unwrap_or(&Value::Null)),
                    })?;
                    at = At::After(Id::Slot(slot));
                }
                Some(element) => {
                    let ranked = rank;
                    rank += 1;
                    if stays.contains(ranked) {
                        at = At::After(element.position);
                    } else {
                        at =
                            At::After(Id::Slot(self.sequence_move(target, element.element, at)?));
                    }
                }
            }
        }
        Ok(())
    }

    fn sequence_move(&mut self, target: Ref, element: Id, at: At) -> Result<u32, StorageError> {
        let target = self.target(target)?;
        let element = self.reference(element, IdentityKind::Element, Output::Element)?;
        let anchor = self.anchor(at, IdentityKind::Position)?;
        self.push(Command::SequenceMove {
            target,
            element,
            anchor,
        })
    }

    /// A list's items by `_id` (`Nested.#list`).
    fn list(
        &mut self,
        target: Ref,
        item: &HashMap<String, Shape>,
        before: Option<&Value>,
        after: Option<&Value>,
        fresh: bool,
    ) -> Result<(), StorageError> {
        let elements: Vec<(String, BaseElement)> = if fresh {
            Vec::new()
        } else {
            self.elements(target)?
        };
        let index: FxHashMap<&str, usize> = elements
            .iter()
            .enumerate()
            .map(|(at, (id, _))| (id.as_str(), at))
            .collect();
        // An item keeps its `_id` among its keys: a map's diff never writes a nested `_id`.
        let previous: FxHashMap<&str, &Object> = listed(before)?
            .into_iter()
            .map(|(id, value)| (id.unwrap_or_default(), value))
            .collect();
        let written = listed(after)?;
        let mut kept: FxHashSet<&str> = FxHashSet::default();
        for (id, _) in &written {
            if let Some(id) = id {
                if !index.contains_key(id) {
                    return Err(invalid(format!(
                        "A list item names _id {id}, which it never held"
                    )));
                }
                kept.insert(id);
            }
        }
        for (id, element) in &elements {
            if !kept.contains(id.as_str()) {
                let target = self.target(target)?;
                let element =
                    self.reference(element.element, IdentityKind::Element, Output::Element)?;
                self.push(Command::SequenceRetract { target, element })?;
            }
        }
        let stays = stable(
            &written
                .iter()
                .filter_map(|(id, _)| index.get((*id)?).copied())
                .collect::<Vec<_>>(),
        );
        let mut at = At::Start;
        let mut rank = 0;
        for (position, (id, value)) in written.iter().enumerate() {
            self.path.push(Step::Index(index_step(position)?));
            let Some(id) = id else {
                let created = self.create(
                    &Shape::Map(clone_keys(item)),
                    &Value::Object((*value).clone()),
                )?;
                let anchor = self.anchor(at, IdentityKind::Position)?;
                let value = self.container_item(created)?;
                let target = self.target(target)?;
                let slot = self.push(Command::SequenceInsert {
                    target,
                    anchor,
                    value,
                })?;
                self.inserted.push((slot, self.path.clone()));
                self.path.pop();
                at = At::After(Id::Slot(slot));
                continue;
            };
            let Some(&held) = index.get(id).map(|&at| &elements[at].1) else {
                self.path.pop();
                continue;
            };
            let ranked = rank;
            rank += 1;
            if stays.contains(ranked) {
                at = At::After(held.position);
            } else {
                at = At::After(Id::Slot(self.sequence_move(target, held.element, at)?));
            }
            let item_ref = held
                .item
                .ok_or_else(|| invalid(format!("A list item {id} holds no object to edit")))?;
            // An item written as it was read authors nothing, and is not read again.
            let was = previous.get(id).copied().unwrap_or(&EMPTY);
            if !same_fields(was, value) {
                self.map(item_ref, item, was, value, false)?;
            }
            self.path.pop();
        }
        Ok(())
    }

    /// A tree's nodes by `_id`, parents before children (`Nested.#tree`).
    #[expect(clippy::too_many_lines, reason = "one port of one law")]
    fn tree(
        &mut self,
        target: Ref,
        item: &HashMap<String, Shape>,
        before: Option<&Value>,
        after: Option<&Value>,
        fresh: bool,
    ) -> Result<(), StorageError> {
        let nodes: Vec<(String, BaseNode)> = if fresh {
            Vec::new()
        } else {
            self.nodes(target)?
        };
        let index: HashMap<&str, usize> = nodes
            .iter()
            .enumerate()
            .map(|(at, (id, _))| (id.as_str(), at))
            .collect();
        let mut previous: HashMap<String, Object> = HashMap::new();
        let mut walk = forest(before)?;
        while let Some(node) = walk.pop() {
            if let Some(id) = node.id {
                previous.insert(id, node.value);
            }
            walk.extend(node.children);
        }
        let written = forest(after)?;
        let mut kept: HashSet<String> = HashSet::new();
        let mut all: Vec<&Written> = written.iter().collect();
        while let Some(node) = all.pop() {
            if let Some(id) = &node.id {
                if !index.contains_key(id.as_str()) || kept.contains(id) {
                    return Err(invalid(format!(
                        "A tree node names _id {id}, which it never held"
                    )));
                }
                kept.insert(id.clone());
            }
            all.extend(node.children.iter());
        }
        let empty = Object::new();
        let new_parent = "\u{0}new".to_owned();
        let outer = self.path.clone();
        let mut pending: Vec<Level<'_>> = vec![(None, None, written.as_slice(), outer.clone())];
        let mut next = 0;
        while let Some((parent, parent_node, siblings, level)) = pending.get(next).cloned() {
            next += 1;
            let stays = stable(
                &siblings
                    .iter()
                    .filter_map(|sibling| {
                        let id = sibling.id.as_deref()?;
                        let &at = index.get(id)?;
                        (nodes[at].1.parent == parent).then_some(at)
                    })
                    .collect::<Vec<_>>(),
            );
            let mut at = At::Start;
            let mut rank = 0;
            let mut children: Vec<Level<'_>> = Vec::new();
            for (position, sibling) in siblings.iter().enumerate() {
                self.path.clone_from(&level);
                self.path.push(Step::Index(index_step(position)?));
                let placed;
                let id;
                if let Some(sibling_id) = &sibling.id {
                    id = sibling_id.clone();
                    let Some(&held_at) = index.get(id.as_str()) else {
                        continue;
                    };
                    let held = &nodes[held_at].1;
                    placed = held.node;
                    let ranked = (held.parent == parent).then(|| {
                        rank += 1;
                        rank - 1
                    });
                    if ranked.is_some_and(|ranked| stays.contains(ranked)) {
                        at = At::After(held.position);
                    } else {
                        let command_target = self.target(target)?;
                        let node = self.reference(held.node, IdentityKind::Node, Output::Node)?;
                        let parent_ref = parent_node
                            .map(|parent| self.reference(parent, IdentityKind::Node, Output::Node))
                            .transpose()?;
                        let anchor = self.anchor(at, IdentityKind::Position)?;
                        let slot = self.push(Command::TreeMove {
                            target: command_target,
                            node,
                            parent: parent_ref,
                            anchor,
                        })?;
                        at = At::After(Id::Slot(slot));
                    }
                    let item_ref = held.item.ok_or_else(|| {
                        invalid(format!("A tree node {id} holds no object to edit"))
                    })?;
                    let was = previous.get(&id).unwrap_or(&empty);
                    if !same_fields(was, &sibling.value) {
                        self.map(item_ref, item, was, &sibling.value, false)?;
                    }
                } else {
                    let created = self.create(
                        &Shape::Map(clone_keys(item)),
                        &Value::Object(sibling.value.clone()),
                    )?;
                    let value = self.container_item(created)?;
                    let command_target = self.target(target)?;
                    let parent_ref = parent_node
                        .map(|parent| self.reference(parent, IdentityKind::Node, Output::Node))
                        .transpose()?;
                    let anchor = self.anchor(at, IdentityKind::Position)?;
                    let slot = self.push(Command::TreeInsert {
                        target: command_target,
                        parent: parent_ref,
                        anchor,
                        value,
                    })?;
                    self.inserted.push((slot, self.path.clone()));
                    at = At::After(Id::Slot(slot));
                    placed = Id::Slot(slot);
                    id = String::new();
                }
                if !sibling.children.is_empty() {
                    let mut path = self.path.clone();
                    path.push(Step::Key("children".to_owned()));
                    children.push((
                        Some(if id.is_empty() {
                            new_parent.clone()
                        } else {
                            id
                        }),
                        Some(placed),
                        sibling.children.as_slice(),
                        path,
                    ));
                }
            }
            pending.extend(children);
        }
        self.path = outer;
        for (id, held) in &nodes {
            // A dropped node under a dropped parent goes with its parent's subtree.
            if kept.contains(id)
                || held
                    .parent
                    .as_ref()
                    .is_some_and(|parent| !kept.contains(parent))
            {
                continue;
            }
            let command_target = self.target(target)?;
            let node = self.reference(held.node, IdentityKind::Node, Output::Node)?;
            self.push(Command::TreeRetract {
                target: command_target,
                node,
            })?;
        }
        Ok(())
    }
}

/// One level of a tree's walk: its parent's `_id` (a new parent's stand-in), the parent's node,
/// the written siblings, and where their array stands in the written value.
type Level<'w> = (Option<String>, Option<Id>, &'w [Written], Vec<Step>);

/// A run of written characters: base characters kept in place from `Base`, or characters this
/// write inserted at base index `anchor`. `at` is where the run starts in the written text.
#[derive(Clone, Copy, Debug)]
struct Piece {
    at: usize,
    length: usize,
    source: Source,
}

#[derive(Clone, Copy, Debug)]
enum Source {
    Base(usize),
    Inserted { slot: u32, anchor: usize },
}

/// Characters `from` up to `to` of one piece, which hold `wanted` of a key and held `had`.
#[derive(Clone, Debug)]
struct Cut {
    from: usize,
    to: usize,
    wanted: Option<Vec<u8>>,
    had: Option<Vec<u8>>,
}

/// One key's value, its index key, over characters `from` up to `to`.
#[derive(Clone, Debug)]
struct Span {
    from: isize,
    to: isize,
    value: Vec<u8>,
}

struct Mark<'v> {
    from: usize,
    to: usize,
    key: String,
    value: &'v Value,
}

/// Each key's marks as disjoint ascending spans, a later mark winning where marks of a key
/// overlap.
/// One mark of a key: its order among the marks, its range, and its value's index key.
type Covering = (usize, usize, usize, Vec<u8>);

fn spans(marks: &[Mark<'_>]) -> HashMap<String, Vec<Span>> {
    let mut by_key: Vec<(String, Vec<Covering>)> = Vec::new();
    for (index, mark) in marks.iter().enumerate() {
        if mark.from >= mark.to {
            continue;
        }
        let entry = (index, mark.from, mark.to, value_key(mark.value));
        match by_key.iter_mut().find(|(key, _)| *key == mark.key) {
            Some((_, held)) => held.push(entry),
            None => by_key.push((mark.key.clone(), vec![entry])),
        }
    }
    let mut out = HashMap::new();
    for (key, entries) in by_key {
        let mut bounds: Vec<usize> = entries.iter().flat_map(|e| [e.1, e.2]).collect();
        bounds.sort_unstable();
        bounds.dedup();
        let mut starts: Vec<&Covering> = entries.iter().collect();
        starts.sort_by_key(|entry| entry.1);
        let mut covering: std::collections::BinaryHeap<(usize, usize)> =
            std::collections::BinaryHeap::new();
        let mut found: Vec<Span> = Vec::new();
        let mut next = 0;
        for (rank, &from) in bounds.iter().enumerate() {
            let Some(&to) = bounds.get(rank + 1) else {
                break;
            };
            while let Some(entry) = starts.get(next).filter(|entry| entry.1 <= from) {
                covering.push((entry.0, next));
                next += 1;
            }
            while covering.peek().is_some_and(|&(_, at)| starts[at].2 <= from) {
                covering.pop();
            }
            let Some(&(_, top)) = covering.peek() else {
                continue;
            };
            let value = &starts[top].3;
            match found.last_mut() {
                Some(last) if last.to == isize_of(from) && last.value == *value => {
                    last.to = isize_of(to);
                }
                _ => found.push(Span {
                    from: isize_of(from),
                    to: isize_of(to),
                    value: value.clone(),
                }),
            }
        }
        out.insert(key, found);
    }
    out
}

/// Characters `from` up to `to` cut wherever a span of `after` (written positions) or of
/// `before` (base positions, `shift` added to reach written ones) starts or ends.
fn cuts(from: usize, to: usize, after: &[Span], before: &[Span], shift: isize) -> Vec<Cut> {
    let (from, to) = (isize_of(from), isize_of(to));
    let wanted = overlapping(after, from, to, 0);
    let had = overlapping(before, from, to, shift);
    let mut bounds: Vec<isize> = [from, to]
        .into_iter()
        .chain(
            wanted
                .iter()
                .chain(&had)
                .flat_map(|span| [span.from, span.to]),
        )
        .collect();
    bounds.sort_unstable();
    bounds.dedup();
    let mut found = Vec::new();
    let (mut left, mut right) = (0, 0);
    for (rank, &start) in bounds.iter().enumerate() {
        let Some(&end) = bounds.get(rank + 1) else {
            break;
        };
        while wanted.get(left).is_some_and(|span| span.to <= start) {
            left += 1;
        }
        while had.get(right).is_some_and(|span| span.to <= start) {
            right += 1;
        }
        found.push(Cut {
            from: usize_of(start),
            to: usize_of(end),
            wanted: value_at(wanted.get(left), start),
            had: value_at(had.get(right), start),
        });
    }
    found
}

fn value_at(span: Option<&Span>, at: isize) -> Option<Vec<u8>> {
    span.filter(|span| span.from <= at)
        .map(|span| span.value.clone())
}

/// The spans overlapping `from` up to `to` once `shift` is added, clipped to it.
fn overlapping(held: &[Span], from: isize, to: isize, shift: isize) -> Vec<Span> {
    let start = held.partition_point(|span| span.to + shift <= from);
    held[start..]
        .iter()
        .take_while(|span| span.from + shift < to)
        .map(|span| Span {
            from: from.max(span.from + shift),
            to: to.min(span.to + shift),
            value: span.value.clone(),
        })
        .collect()
}

/// Appends one scalar to runs, extending the last when it is the next of the same write.
fn run_of(runs: &mut Vec<ScalarRun>, scalar: Scalar) {
    if let Some(open) = runs.last_mut() {
        if open.scalar.operation == scalar.operation
            && open.scalar.offset + open.count == scalar.offset
        {
            open.count += 1;
            return;
        }
    }
    runs.push(ScalarRun { scalar, count: 1 });
}

fn scalar_at(located: &HashMap<usize, Scalar>, index: usize) -> Result<Scalar, StorageError> {
    located
        .get(&index)
        .copied()
        .ok_or_else(|| invalid(format!("A text diff names index {index} past its base.")))
}

/// A tree node as written: its `_id`, its own keys, and its children in order.
struct Written {
    id: Option<String>,
    value: Object,
    children: Vec<Written>,
}

fn forest(value: Option<&Value>) -> Result<Vec<Written>, StorageError> {
    items(value)?
        .into_iter()
        .map(|(id, mut fields)| {
            let children = fields.remove("children");
            Ok(Written {
                id,
                value: fields,
                children: forest(children.as_ref())?,
            })
        })
        .collect()
}

/// A list's items as written: each object's `_id`, when it names one, and its other keys.
fn items(value: Option<&Value>) -> Result<Vec<(Option<String>, Object)>, StorageError> {
    let entries = match value {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(entries)) => entries,
        Some(_) => return Err(invalid("A list or tree field is written as an array.")),
    };
    entries
        .iter()
        .map(|entry| {
            let mut fields = object(Some(entry))?.clone();
            let id = match fields.remove("_id") {
                None => None,
                Some(Value::String(id)) => Some(id),
                Some(_) => {
                    return Err(invalid("A list item's _id is the string it was read with."));
                }
            };
            Ok((id, fields))
        })
        .collect()
}

/// A list's items as written: each object's `_id`, when it names one, and the object itself.
fn listed(value: Option<&Value>) -> Result<Vec<(Option<&str>, &Object)>, StorageError> {
    let entries = match value {
        None | Some(Value::Null) => return Ok(Vec::new()),
        Some(Value::Array(entries)) => entries,
        Some(_) => return Err(invalid("A list or tree field is written as an array.")),
    };
    entries
        .iter()
        .map(|entry| {
            let fields = object(Some(entry))?;
            let id = match fields.get("_id") {
                None => None,
                Some(Value::String(id)) => Some(id.as_str()),
                Some(_) => {
                    return Err(invalid("A list item's _id is the string it was read with."));
                }
            };
            Ok((id, fields))
        })
        .collect()
}

fn array(value: Option<&Value>) -> Result<&[Value], StorageError> {
    match value {
        None | Some(Value::Null) => Ok(&[]),
        Some(Value::Array(items)) => Ok(items),
        Some(_) => Err(invalid("A list is written as an array.")),
    }
}

static EMPTY: Object = Object::new();

fn object(value: Option<&Value>) -> Result<&Object, StorageError> {
    match value {
        None | Some(Value::Null) => Ok(&EMPTY),
        Some(Value::Object(fields)) => Ok(fields),
        Some(_) => Err(invalid("A document or item is written as an object.")),
    }
}

fn string<'v>(value: Option<&'v Value>, what: &str) -> Result<&'v str, StorageError> {
    match value {
        Some(Value::String(text)) => Ok(text),
        _ => Err(invalid(format!("A text field's {what} value is a string."))),
    }
}

/// What a text field renders once `written` is written to it, its marks as a read renders them:
/// each key's coverage in maximal runs, ordered by start and then key, a later mark winning where
/// marks of a key overlap. A write leaves the field reading back as written, so this is what it
/// renders until something else moves it; `None` for a value no text write accepts.
pub(crate) fn rendered_text(written: &Value) -> Option<Value> {
    if let Value::String(text) = written {
        return Some(Value::String(text.clone()));
    }
    let (text, marks) = rich(Some(written)).ok()?;
    let valued: HashMap<Vec<u8>, &Value> = marks
        .iter()
        .map(|mark| (value_key(mark.value), mark.value))
        .collect();
    let mut runs = Vec::new();
    for (key, spans) in spans(&marks) {
        for span in spans {
            let value = valued.get(&span.value)?;
            let value =
                super::project::canonical(&super::hydrate::canonical(value), 3, &mut |_, _| {
                    Err(invalid("A mark's value names no container."))
                })
                .ok()?;
            runs.push((usize_of(span.from), usize_of(span.to), key.clone(), value));
        }
    }
    Some(Value::Object(value::Object::from([
        ("text", Value::String(text.to_owned())),
        ("marks", super::project::mark_runs(runs)),
    ])))
}

/// A rich text as written: its characters and marks, each mark's range checked.
fn rich(value: Option<&Value>) -> Result<(&str, Vec<Mark<'_>>), StorageError> {
    let Some(Value::Object(fields)) = value else {
        return match value {
            None | Some(Value::Null) => Ok(("", Vec::new())),
            Some(_) => Err(invalid("A document or item is written as an object.")),
        };
    };
    let text = match fields.get("text") {
        None | Some(Value::Null) => "",
        Some(Value::String(text)) => text,
        Some(_) => return Err(invalid("A rich text is written as { text, marks }.")),
    };
    let marks = match fields.get("marks") {
        None | Some(Value::Null) => &[][..],
        Some(Value::Array(marks)) => marks.as_slice(),
        Some(_) => return Err(invalid("A rich text is written as { text, marks }.")),
    };
    // Only a mark's range needs the length, and a text without marks counts nothing.
    let length = if marks.is_empty() {
        0
    } else {
        text.chars().count()
    };
    let refused =
        || invalid("A mark names a key and a range of the text's characters, from up to to.");
    let marks = marks
        .iter()
        .map(|entry| {
            let mark = match entry {
                Value::Object(mark) => mark,
                Value::Null => return Err(refused()),
                _ => return Err(invalid("A document or item is written as an object.")),
            };
            let from = mark.get("from").and_then(index).ok_or_else(refused)?;
            let to = mark.get("to").and_then(index).ok_or_else(refused)?;
            let Some(Value::String(key)) = mark.get("key") else {
                return Err(refused());
            };
            if to > length || from > to {
                return Err(refused());
            }
            Ok(Mark {
                from,
                to,
                key: key.clone(),
                value: mark.get("value").unwrap_or(&Value::Null),
            })
        })
        .collect::<Result<Vec<_>, _>>()?;
    Ok((text, marks))
}

/// A mark's bound: a non-negative safe integer, as a number or an int64.
fn index(value: &Value) -> Option<usize> {
    match value {
        Value::Int64(value) => usize::try_from(*value).ok(),
        Value::Float64(value)
            if value.fract() == 0.0 && *value >= 0.0 && *value <= 9_007_199_254_740_991.0 =>
        {
            #[expect(
                clippy::cast_possible_truncation,
                clippy::cast_sign_loss,
                reason = "checked whole and in range just above"
            )]
            Some(*value as usize)
        }
        _ => None,
    }
}

/// A set's members by index key, in the order written, and the same as a lookup.
type Members<'v> = (Vec<(Vec<u8>, &'v Value)>, HashMap<Vec<u8>, &'v Value>);

fn members<'v>(value: Option<&'v Value>, what: &str) -> Result<Members<'v>, StorageError> {
    let Some(Value::Array(values)) = value else {
        return Err(invalid(format!("A set field's {what} value is an array.")));
    };
    let mut ordered: Vec<(Vec<u8>, &Value)> = Vec::new();
    let mut lookup: HashMap<Vec<u8>, &Value> = HashMap::new();
    for member in values {
        let key = value_key(member);
        if lookup.insert(key.clone(), member).is_some() {
            if let Some(held) = ordered.iter_mut().find(|(held, _)| *held == key) {
                held.1 = member;
            }
        } else {
            ordered.push((key, member));
        }
    }
    Ok((ordered, lookup))
}

/// A count as the exact integer it holds, whether a float or an int64 carried it.
fn integer(value: &Value) -> Option<merge::integer::Integer> {
    match value {
        Value::Int64(value) => Some(merge::integer::Integer::from(*value)),
        Value::Float64(value) if value.is_finite() && value.fract() == 0.0 => {
            merge::integer::Integer::parse(&format!("{value:.0}"))
        }
        _ => None,
    }
}

/// Each value keyed by its occurrence: the `n`th time a value appears.
fn occurrences(values: &[Value]) -> Vec<(Vec<u8>, usize)> {
    let mut seen: HashMap<Vec<u8>, usize> = HashMap::new();
    values
        .iter()
        .map(|value| {
            let key = value_key(value);
            let count = seen.entry(key.clone()).or_insert(0);
            let occurrence = *count;
            *count += 1;
            (key, occurrence)
        })
        .collect()
}

/// The ranks, among the kept items in written order, that stay where the base put them: the
/// longest run increasing in base position, patience sorted in O(n log n).
fn stable(positions: &[usize]) -> Stable {
    let mut tails: Vec<usize> = Vec::new();
    let mut links: Vec<Option<usize>> = vec![None; positions.len()];
    for (rank, &position) in positions.iter().enumerate() {
        let low = tails.partition_point(|&tail| positions[tail] < position);
        if low > 0 {
            links[rank] = Some(tails[low - 1]);
        }
        if low == tails.len() {
            tails.push(rank);
        } else {
            tails[low] = rank;
        }
    }
    let mut run = vec![false; positions.len()];
    let mut rank = tails.last().copied();
    while let Some(at) = rank {
        run[at] = true;
        rank = links[at];
    }
    Stable(run)
}

/// The ranks [`stable`] keeps in place, one flag a rank.
struct Stable(Vec<bool>);

impl Stable {
    fn contains(&self, rank: usize) -> bool {
        self.0.get(rank).copied().unwrap_or(false)
    }
}

/// One text splice: `remove` base scalars from `index` on, then `insert` there.
#[derive(Debug)]
struct Splice {
    index: usize,
    remove: usize,
    insert: String,
}

/// The base indexes a text diff's splices name: each removed scalar, and each insert's anchor.
fn patch_indexes(diff: &[Splice]) -> Vec<usize> {
    let mut indexes = Vec::new();
    let mut seen = HashSet::new();
    for splice in diff {
        if splice.index > 0 && !splice.insert.is_empty() && seen.insert(splice.index - 1) {
            indexes.push(splice.index - 1);
        }
        for index in splice.index..splice.index + splice.remove {
            if seen.insert(index) {
                indexes.push(index);
            }
        }
    }
    indexes
}

/// The text law (`Diff.#text`): the common prefix and suffix trimmed in UTF-16 code units and
/// pulled back off any surrogate pair they split, the window between diffed by Myers.
///
/// The trim compares the UTF-8 bytes in place, a chunk at a time, and steps back to a scalar
/// boundary: a common UTF-16 prefix pulled back off a split pair is exactly the common prefix of
/// whole scalars, and likewise the suffix. The one place the code units differ is a prefix that
/// split a pair (both strings' next scalars share their high surrogate): the law caps the suffix
/// one unit short of the shorter string's remainder there, which drops that pair from a suffix
/// that would cover it.
fn text_diff(base: &str, written: &str) -> Vec<Splice> {
    let (old, new) = (base.as_bytes(), written.as_bytes());
    let shorter = old.len().min(new.len());
    let mut prefix = common_prefix(old, new);
    while !base.is_char_boundary(prefix) {
        prefix -= 1;
    }
    let mut suffix = common_suffix(&old[prefix..], &new[prefix..]);
    while !base.is_char_boundary(old.len() - suffix) {
        suffix -= 1;
    }
    if prefix + suffix == shorter && split_pair(&base[prefix..], &written[prefix..]) {
        suffix -= 4;
    }
    let (old_window, new_window) = (
        &base[prefix..base.len() - suffix],
        &written[prefix..written.len() - suffix],
    );
    if old_window.is_empty() && new_window.is_empty() {
        return Vec::new();
    }
    let removed: Vec<u32> = old_window.chars().map(u32::from).collect();
    let inserted: Vec<u32> = new_window.chars().map(u32::from).collect();
    let offset = base[..prefix].chars().count();
    let hunks = window(&removed, &inserted).unwrap_or_else(|| {
        vec![Splice {
            index: 0,
            remove: removed.len(),
            insert: new_window.to_owned(),
        }]
    });
    hunks
        .into_iter()
        .map(|hunk| Splice {
            index: offset + hunk.index,
            ..hunk
        })
        .collect()
}

/// The bytes `left` and `right` share from their start, compared a chunk at a time.
fn common_prefix(left: &[u8], right: &[u8]) -> usize {
    const CHUNK: usize = 16;
    let shorter = left.len().min(right.len());
    let mut at = 0;
    while at + CHUNK <= shorter && left[at..at + CHUNK] == right[at..at + CHUNK] {
        at += CHUNK;
    }
    while at < shorter && left[at] == right[at] {
        at += 1;
    }
    at
}

/// The bytes `left` and `right` share at their end, compared a chunk at a time.
fn common_suffix(left: &[u8], right: &[u8]) -> usize {
    const CHUNK: usize = 16;
    let shorter = left.len().min(right.len());
    let (left_end, right_end) = (left.len(), right.len());
    let mut at = 0;
    while at + CHUNK <= shorter
        && left[left_end - at - CHUNK..left_end - at]
            == right[right_end - at - CHUNK..right_end - at]
    {
        at += CHUNK;
    }
    while at < shorter && left[left_end - at - 1] == right[right_end - at - 1] {
        at += 1;
    }
    at
}

/// Whether `left` and `right` each start with a scalar outside the Basic Multilingual Plane and
/// the two share their high surrogate, so a UTF-16 prefix running into them splits the pair.
fn split_pair(left: &str, right: &str) -> bool {
    let high = |text: &str| {
        text.chars()
            .next()
            .filter(|scalar| u32::from(*scalar) > 0xffff)
            .map(|scalar| (u32::from(scalar) - 0x1_0000) >> 10)
    };
    high(left).is_some_and(|unit| high(right) == Some(unit))
}

/// Myers' greedy diff of the window, or `None` once it spends its work budget or needs more
/// than [`value::Limits::DIFF_HUNKS`] hunks.
fn window(removed: &[u32], inserted: &[u32]) -> Option<Vec<Splice>> {
    if removed.is_empty() || inserted.is_empty() {
        return None;
    }
    let edits = Myers::new(
        removed,
        inserted,
        DIFF_WORK * (removed.len() + inserted.len()),
    )
    .script()?;
    let mut hunks: Vec<Splice> = Vec::new();
    for edit in edits {
        let reaches = hunks
            .last()
            .is_some_and(|open| open.index + open.remove == edit.at);
        if !reaches {
            hunks.push(Splice {
                index: edit.at,
                remove: 0,
                insert: String::new(),
            });
        }
        let hunk = hunks.last_mut()?;
        if edit.remove {
            hunk.remove += 1;
        } else {
            hunk.insert.push(char::from_u32(edit.scalar)?);
        }
    }
    (hunks.len() <= value::Limits::DIFF_HUNKS).then_some(hunks)
}

/// One step of an edit script: the base scalar at `at` removed, or `scalar` inserted there.
struct Edit {
    at: usize,
    remove: bool,
    scalar: u32,
}

/// Myers' greedy diff in linear space, as `merge/myers.ts` searches it: the same rounds,
/// comparisons and choices, so the same script.
struct Myers<'w> {
    removed: &'w [u32],
    inserted: &'w [u32],
    rounds: isize,
    max: isize,
    v: Vec<isize>,
    budget: usize,
}

impl<'w> Myers<'w> {
    fn new(removed: &'w [u32], inserted: &'w [u32], budget: usize) -> Self {
        let rounds = isize_of(removed.len() + inserted.len());
        #[expect(
            clippy::cast_possible_truncation,
            clippy::cast_precision_loss,
            reason = "a budget's square root is far inside isize"
        )]
        let bound = ((2.0 * budget as f64).sqrt().floor() as isize) + 2;
        let max = rounds.min(bound) + 1;
        Self {
            removed,
            inserted,
            rounds,
            max,
            v: vec![0; usize_of(2 * max + 1)],
            budget,
        }
    }

    fn at(v: &[isize], index: isize) -> isize {
        usize::try_from(index)
            .ok()
            .and_then(|index| v.get(index))
            .copied()
            .unwrap_or(0)
    }

    fn set(v: &mut [isize], index: isize, value: isize) {
        if let Some(slot) = usize::try_from(index)
            .ok()
            .and_then(|index| v.get_mut(index))
        {
            *slot = value;
        }
    }

    fn equal(&self, x: isize, y: isize) -> bool {
        self.removed.get(usize_of(x)) == self.inserted.get(usize_of(y))
    }

    #[expect(
        clippy::many_single_char_names,
        reason = "the names Myers' paper and merge/myers.ts use"
    )]
    fn script(mut self) -> Option<Vec<Edit>> {
        let n = isize_of(self.removed.len());
        let m = isize_of(self.inserted.len());
        let max = self.max;
        let mut first: Option<Vec<isize>> = None;
        let mut spent = 0;
        let mut d = 0;
        while d <= self.rounds {
            let mut k = -d;
            while k <= d {
                let down = k == -d
                    || (k != d && Self::at(&self.v, k - 1 + max) < Self::at(&self.v, k + 1 + max));
                let mut x = if down {
                    Self::at(&self.v, k + 1 + max)
                } else {
                    Self::at(&self.v, k - 1 + max) + 1
                };
                let mut y = x - k;
                while x < n && y < m && self.equal(x, y) {
                    x += 1;
                    y += 1;
                    spent += 1;
                }
                spent += 1;
                Self::set(&mut self.v, k + max, x);
                if x >= n && y >= m {
                    let mut edits = Vec::new();
                    if d > 0 {
                        if let Some(first) = first {
                            self.solve(0, &first, d, k, &mut edits);
                        }
                    }
                    return Some(edits);
                }
                k += 2;
            }
            if d == 0 {
                first = Some(self.v[usize_of(max)..=usize_of(max)].to_vec());
            }
            if spent > self.budget {
                return None;
            }
            d += 1;
        }
        None
    }

    fn solve(&mut self, a: isize, band: &[isize], b: isize, kb: isize, edits: &mut Vec<Edit>) {
        if b == a + 1 {
            let down =
                kb == -b || (kb != b && Self::at(band, kb - 1 + a) < Self::at(band, kb + 1 + a));
            let previous = if down { kb + 1 } else { kb - 1 };
            let at = Self::at(band, previous + a);
            let scalar = if down {
                self.inserted
                    .get(usize_of(at - previous))
                    .copied()
                    .unwrap_or(0)
            } else {
                0
            };
            edits.push(Edit {
                at: usize_of(at),
                remove: !down,
                scalar,
            });
            return;
        }
        let middle = (a + b) >> 1;
        let (halfway, diagonal) = self.middle(a, band, middle, b, kb);
        self.solve(a, band, middle, diagonal, edits);
        self.solve(middle, &halfway, b, kb, edits);
    }

    #[expect(
        clippy::many_single_char_names,
        reason = "the names Myers' paper and merge/myers.ts use"
    )]
    fn middle(
        &mut self,
        a: isize,
        band: &[isize],
        middle: isize,
        b: isize,
        kb: isize,
    ) -> (Vec<isize>, isize) {
        let n = isize_of(self.removed.len());
        let m = isize_of(self.inserted.len());
        let max = self.max;
        let start = usize_of(max - a);
        self.v[start..start + band.len()].copy_from_slice(band);
        let mut ancestor = vec![0_isize; usize_of(2 * b + 1)];
        let mut halfway = band.to_vec();
        for d in a + 1..=b {
            let mut k = -d;
            while k <= d {
                let down = k == -d
                    || (k != d && Self::at(&self.v, k - 1 + max) < Self::at(&self.v, k + 1 + max));
                let previous = if down { k + 1 } else { k - 1 };
                let mut x = if down {
                    Self::at(&self.v, k + 1 + max)
                } else {
                    Self::at(&self.v, k - 1 + max) + 1
                };
                let mut y = x - k;
                while x < n && y < m && self.equal(x, y) {
                    x += 1;
                    y += 1;
                }
                Self::set(&mut self.v, k + max, x);
                if d == middle {
                    Self::set(&mut ancestor, k + b, k);
                } else if d > middle {
                    let inherited = Self::at(&ancestor, previous + b);
                    Self::set(&mut ancestor, k + b, inherited);
                }
                k += 2;
            }
            if d == middle {
                halfway = self.v[usize_of(max - middle)..usize_of(max + middle + 1)].to_vec();
            }
        }
        (halfway, Self::at(&ancestor, kb + b))
    }
}

/// Strings compared as JavaScript's default sort compares them: by UTF-16 code units.
fn compare_text(left: &str, right: &str) -> std::cmp::Ordering {
    left.encode_utf16().cmp(right.encode_utf16())
}

/// A value's Convex index key: equal exactly when Convex holds the values equal.
fn value_key(value: &Value) -> Vec<u8> {
    super::hydrate::canonical(value).key()
}

/// Whether two values are one value as Convex holds them, compared in place as their canonical
/// encodings compare: a float by its bits (`-0` apart from `0`, every NaN one), an int64 apart
/// from a float, an object by its fields in key order.
fn same(left: &Value, right: &Value) -> bool {
    match (left, right) {
        (Value::Null | Value::CommitTs, Value::Null | Value::CommitTs) => true,
        (Value::Int64(left), Value::Int64(right)) => left == right,
        (Value::Float64(left), Value::Float64(right)) => {
            (left.is_nan() && right.is_nan()) || left.to_bits() == right.to_bits()
        }
        (Value::Boolean(left), Value::Boolean(right)) => left == right,
        (Value::String(left), Value::String(right)) => left == right,
        (Value::Bytes(left), Value::Bytes(right)) => left == right,
        (Value::Array(left), Value::Array(right)) => {
            left.len() == right.len() && left.iter().zip(right).all(|(l, r)| same(l, r))
        }
        (Value::Object(left), Value::Object(right)) => same_fields(left, right),
        _ => false,
    }
}

fn same_fields(left: &Object, right: &Object) -> bool {
    left.len() == right.len()
        && left
            .iter()
            .zip(right.iter())
            .all(|((lk, lv), (rk, rv))| lk == rk && same(lv, rv))
}

fn clone_keys(keys: &HashMap<String, Shape>) -> HashMap<String, Shape> {
    keys.iter()
        .map(|(key, shape)| (key.clone(), shape.clone_shape()))
        .collect()
}

impl Shape {
    fn clone_shape(&self) -> Self {
        match self {
            Self::Value => Self::Value,
            Self::Text { marks } => Self::Text { marks: *marks },
            Self::Count => Self::Count,
            Self::Set => Self::Set,
            Self::Cell => Self::Cell,
            Self::Map(keys) => Self::Map(clone_keys(keys)),
            Self::List(item) => Self::List(Box::new(item.clone_shape())),
            Self::Tree(item) => Self::Tree(Box::new(item.clone_shape())),
        }
    }
}

const fn kind(kind: ContainerKind) -> Kind {
    match kind {
        ContainerKind::Cell => Kind::Cell,
        ContainerKind::Count => Kind::Count,
        ContainerKind::Set => Kind::Set,
        ContainerKind::Map => Kind::Map,
        ContainerKind::Sequence => Kind::Sequence,
        ContainerKind::Text => Kind::Text,
        ContainerKind::Tree => Kind::Tree,
    }
}

fn isize_of(value: usize) -> isize {
    isize::try_from(value).unwrap_or(isize::MAX)
}

fn usize_of(value: isize) -> usize {
    usize::try_from(value).unwrap_or(0)
}

/// Fills `_id` into the item or node at `path` in `value`, as the group that inserted it names it.
pub(crate) fn assign(value: &mut Value, path: &[Step], id: &str) {
    let mut at = value;
    for step in path {
        let next = match (step, at) {
            (Step::Index(index), Value::Array(items)) => usize::try_from(*index)
                .ok()
                .and_then(|index| items.get_mut(index)),
            (Step::Key(key), Value::Object(fields)) => fields.get_mut(key),
            _ => None,
        };
        let Some(next) = next else {
            return;
        };
        at = next;
    }
    if let Value::Object(fields) = at {
        fields.insert("_id", Value::String(id.to_owned()));
    }
}

fn index_step(position: usize) -> Result<u32, StorageError> {
    u32::try_from(position).map_err(|_| invalid("A list holds more items than a path names"))
}

fn invalid(message: impl Into<String>) -> StorageError {
    StorageError::InvalidArgument(message.into())
}

fn read_error(error: impl std::fmt::Display) -> StorageError {
    StorageError::Unsatisfiable(format!("merge materialized read refused: {error}"))
}
