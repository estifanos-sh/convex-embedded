//! Candidate package-private binding behavior subject. This is a test oracle, not an engine.
#![allow(unreachable_pub)]

use std::{
    cell::RefCell,
    cmp::Ordering,
    collections::{HashMap, HashSet},
    fmt::Write as _,
    panic::{catch_unwind, AssertUnwindSafe},
    rc::Rc,
};

use super::protocol_model::{CanonicalValue, ContainerKind, Group, Operation, Scenario};

pub const MAX_PAGE_ITEMS: usize = 64;
pub const MAX_CURSOR_BYTES: usize = 256;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum PositionKind {
    Sequence,
    Text,
    Tree,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Position {
    pub field: String,
    pub epoch: String,
    pub container_id: String,
    pub kind: PositionKind,
    pub id: Option<String>,
    pub parent_node_id: Option<String>,
}

#[derive(Clone, Debug, Eq, PartialEq)]
#[allow(clippy::struct_field_names)]
pub struct Page<T> {
    pub page: Vec<T>,
    pub is_done: bool,
    pub continue_cursor: String,
}

#[derive(Clone, Debug, PartialEq)]
pub struct RegisterEntry {
    pub operation_id: String,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MapEntry {
    pub key: String,
    pub operation_id: String,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct SequenceEntry {
    pub id: String,
    pub position_id: String,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextScalarEntry {
    pub id: String,
    pub value: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct TextRun {
    pub text: String,
    pub scalar_ids: Vec<String>,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TextMark {
    pub key: String,
    pub operation_id: String,
    pub value: CanonicalValue,
}

#[derive(Clone, Debug, PartialEq)]
pub struct TreeEntry {
    pub id: String,
    pub parent_node_id: Option<String>,
    pub position_id: String,
    pub value: CanonicalValue,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContainerState {
    Active,
    Dormant,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ContainerRead {
    pub id: String,
    pub kind: ContainerKind,
    pub state: ContainerState,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct Priority(usize, String, u128, usize);

impl Ord for Priority {
    fn cmp(&self, other: &Self) -> Ordering {
        self.0
            .cmp(&other.0)
            .then_with(|| self.1.as_bytes().cmp(other.1.as_bytes()))
            .then_with(|| self.2.cmp(&other.2))
            .then_with(|| self.3.cmp(&other.3))
    }
}

impl PartialOrd for Priority {
    fn partial_cmp(&self, other: &Self) -> Option<Ordering> {
        Some(self.cmp(other))
    }
}

#[derive(Clone, Debug)]
struct Located {
    operation: Operation,
    priority: Priority,
    emitted: bool,
}

#[derive(Clone, Debug)]
struct Placement {
    id: String,
    item_id: String,
    after: Option<String>,
    parent: Option<String>,
    priority: Priority,
    emitted: bool,
}

#[derive(Clone, Debug)]
struct Scalar {
    id: String,
    value: char,
    after: Option<String>,
    priority: Priority,
    visible: bool,
}

#[derive(Clone, Debug)]
struct Cursor {
    read_key: String,
    generation: usize,
    offset: usize,
}

pub struct ReadSubject {
    pub field: String,
    pub epoch: String,
    pub container_id: String,
    scenario: Scenario,
    delivery: Vec<String>,
    // The state this delivery actually produces: a prefix names a partial delivery and its own
    // expected, so a source pinned to that delivery must read it rather than the whole scenario's.
    materialized: serde_json::Value,
    operations: Vec<Located>,
    cursors: HashMap<String, Cursor>,
    cursor_counter: usize,
    generation: usize,
    handle_id: usize,
    closed: bool,
}

impl ReadSubject {
    pub fn new(
        handle_id: usize,
        field: String,
        epoch: String,
        scenario: Scenario,
        container_id: String,
        delivery: Option<Vec<String>>,
    ) -> Result<Self, String> {
        if scenario.epoch != epoch
            || scenario.containers.len() != 1
            || scenario.containers[0].id != container_id
        {
            return Err("binding source scope mismatch".to_owned());
        }
        let delivery = delivery.unwrap_or_else(|| scenario.deliveries[0].clone());
        let operations = locate(&scenario, &delivery)?;
        let materialized = scenario
            .prefixes
            .iter()
            .find(|candidate| candidate.delivery == delivery)
            .map_or_else(
                || scenario.expected.clone(),
                |prefix| prefix.expected.clone(),
            );
        Ok(Self {
            field,
            epoch,
            container_id,
            scenario,
            delivery,
            materialized,
            operations,
            cursors: HashMap::new(),
            cursor_counter: 0,
            generation: 0,
            handle_id,
            closed: false,
        })
    }

    pub fn reopen(&self, handle_id: usize) -> Result<Self, String> {
        self.require_open()?;
        Self::new(
            handle_id,
            self.field.clone(),
            self.epoch.clone(),
            self.scenario.clone(),
            self.container_id.clone(),
            Some(self.delivery.clone()),
        )
    }

    pub fn invalidate(&mut self) -> Result<(), String> {
        self.require_open()?;
        self.generation += 1;
        Ok(())
    }

    pub fn close(&mut self) {
        self.closed = true;
    }

    pub fn register_get(&self) -> Result<Option<RegisterEntry>, String> {
        self.require_kind(ContainerKind::Register)?;
        Ok(self
            .operations
            .iter()
            .filter(|fact| fact.emitted)
            .filter_map(|fact| match &fact.operation {
                Operation::RegisterAssign { id, value, .. } => Some((fact, id, value)),
                _ => None,
            })
            .max_by(|(left, ..), (right, ..)| left.priority.cmp(&right.priority))
            .map(|(_, id, value)| RegisterEntry {
                operation_id: id.clone(),
                value: value.clone(),
            }))
    }

    pub fn count_get(&self) -> Result<String, String> {
        self.require_kind(ContainerKind::Count)?;
        self.expected_container()["value"]
            .as_str()
            .map(str::to_owned)
            .ok_or_else(|| "count materialization is absent".to_owned())
    }

    pub fn set_page(
        &mut self,
        num_items: usize,
        cursor: Option<&str>,
    ) -> Result<Page<CanonicalValue>, String> {
        self.require_kind(ContainerKind::Set)?;
        let values = serde_json::from_value::<Vec<CanonicalValue>>(
            self.expected_container()["values"].clone(),
        )
        .map_err(|error| format!("invalid materialized set: {error}"))?;
        self.page("set.list", &values, num_items, cursor)
    }

    pub fn set_has(&self, value: &CanonicalValue) -> Result<bool, String> {
        self.require_kind(ContainerKind::Set)?;
        let values = serde_json::from_value::<Vec<CanonicalValue>>(
            self.expected_container()["values"].clone(),
        )
        .map_err(|error| format!("invalid materialized set: {error}"))?;
        Ok(values.contains(value))
    }

    pub fn map_page(
        &mut self,
        num_items: usize,
        cursor: Option<&str>,
    ) -> Result<Page<MapEntry>, String> {
        self.require_kind(ContainerKind::Map)?;
        let mut entries = self.expected_container()["entries"]
            .as_array()
            .ok_or_else(|| "map materialization is absent".to_owned())?
            .iter()
            .map(|entry| {
                let key = entry["key"].as_str().expect("validated map key");
                let winner = self
                    .operations
                    .iter()
                    .filter(|fact| fact.emitted)
                    .filter_map(|fact| match &fact.operation {
                        Operation::MapAssign {
                            id, key: candidate, ..
                        } if candidate == key => Some((fact, id)),
                        _ => None,
                    })
                    .max_by(|(left, _), (right, _)| left.priority.cmp(&right.priority))
                    .ok_or_else(|| "map provenance is absent".to_owned())?;
                Ok(MapEntry {
                    key: key.to_owned(),
                    operation_id: winner.1.clone(),
                    value: serde_json::from_value(entry["value"].clone())
                        .map_err(|error| format!("invalid map value: {error}"))?,
                })
            })
            .collect::<Result<Vec<_>, String>>()?;
        entries.sort_by(|left, right| left.key.as_bytes().cmp(right.key.as_bytes()));
        self.page("map.list", &entries, num_items, cursor)
    }

    pub fn map_get(&self, key: &str) -> Result<Option<MapEntry>, String> {
        self.require_kind(ContainerKind::Map)?;
        let mut clone = self.reopen(self.handle_id + 1)?;
        Ok(clone
            .map_page(MAX_PAGE_ITEMS, None)?
            .page
            .into_iter()
            .find(|entry| entry.key == key))
    }

    pub fn sequence_page(
        &mut self,
        num_items: usize,
        cursor: Option<&str>,
    ) -> Result<Page<SequenceEntry>, String> {
        self.require_kind(ContainerKind::Sequence)?;
        let values = self.sequence_visible();
        self.page("sequence.list", &values, num_items, cursor)
    }

    pub fn sequence_get(&self, id: &str) -> Result<Option<SequenceEntry>, String> {
        self.require_kind(ContainerKind::Sequence)?;
        Ok(self
            .sequence_visible()
            .into_iter()
            .find(|entry| entry.id == id))
    }

    pub fn text_page(
        &mut self,
        num_items: usize,
        cursor: Option<&str>,
    ) -> Result<Page<TextRun>, String> {
        self.require_kind(ContainerKind::Text)?;
        let scalars = self
            .text_scalars()
            .into_iter()
            .filter(|scalar| scalar.visible)
            .collect::<Vec<_>>();
        let runs = if scalars.is_empty() {
            Vec::new()
        } else {
            vec![TextRun {
                text: scalars.iter().map(|scalar| scalar.value).collect(),
                scalar_ids: scalars.into_iter().map(|scalar| scalar.id).collect(),
            }]
        };
        self.page("text.list", &runs, num_items, cursor)
    }

    pub fn text_get(&self, id: &str) -> Result<Option<TextScalarEntry>, String> {
        self.require_kind(ContainerKind::Text)?;
        Ok(self
            .text_scalars()
            .into_iter()
            .find(|scalar| scalar.visible && scalar.id == id)
            .map(|scalar| TextScalarEntry {
                id: scalar.id,
                value: scalar.value.to_string(),
            }))
    }

    pub fn text_mark_page(
        &mut self,
        scalar_id: &str,
        num_items: usize,
        cursor: Option<&str>,
    ) -> Result<Page<TextMark>, String> {
        self.require_kind(ContainerKind::Text)?;
        let values = self.text_marks(scalar_id);
        self.page(
            &format!("text.mark.list:{scalar_id}"),
            &values,
            num_items,
            cursor,
        )
    }

    pub fn text_mark_get(&self, scalar_id: &str, key: &str) -> Result<Option<TextMark>, String> {
        self.require_kind(ContainerKind::Text)?;
        Ok(self
            .text_marks(scalar_id)
            .into_iter()
            .find(|entry| entry.key == key))
    }

    pub fn tree_page(
        &mut self,
        parent: Option<&str>,
        num_items: usize,
        cursor: Option<&str>,
    ) -> Result<Page<TreeEntry>, String> {
        self.require_kind(ContainerKind::Tree)?;
        let values = self.tree_visible_children(parent);
        self.page(
            &format!("tree.child.list:{}", parent.unwrap_or("root")),
            &values,
            num_items,
            cursor,
        )
    }

    pub fn tree_get(&self, id: &str) -> Result<Option<TreeEntry>, String> {
        self.require_kind(ContainerKind::Tree)?;
        Ok(self
            .tree_visible_children(None)
            .into_iter()
            .chain(
                self.tree_nodes()
                    .into_iter()
                    .flat_map(|parent| self.tree_visible_children(Some(parent.as_str()))),
            )
            .find(|entry| entry.id == id))
    }

    pub fn container_get(
        &self,
        id: &str,
        kind: ContainerKind,
    ) -> Result<Option<ContainerRead>, String> {
        self.require_open()?;
        let created = self
            .operations
            .iter()
            .find_map(|fact| match &fact.operation {
                Operation::ContainerCreate {
                    id: candidate,
                    kind,
                    ..
                } if candidate == id => Some(*kind),
                _ => None,
            });
        let Some(created_kind) = created else {
            return Ok(None);
        };
        if created_kind != kind {
            return Err("container kind mismatch".to_owned());
        }
        Ok(Some(ContainerRead {
            id: id.to_owned(),
            kind,
            state: if self.materialized.get(id).is_some() {
                ContainerState::Active
            } else {
                ContainerState::Dormant
            },
        }))
    }

    pub fn sequence_capture(&self, index: usize) -> Result<Position, String> {
        self.require_kind(ContainerKind::Sequence)?;
        let visible = self.sequence_visible();
        if index > visible.len() {
            return Err("sequence index out of range".to_owned());
        }
        Ok(self.position(
            PositionKind::Sequence,
            index
                .checked_sub(1)
                .map(|value| visible[value].position_id.clone()),
            None,
        ))
    }

    pub fn sequence_locate(&self, position: &Position) -> Result<usize, String> {
        self.require_position(position, PositionKind::Sequence)?;
        let Some(id) = position.id.as_deref() else {
            return Ok(0);
        };
        let (historical, _, _) = self.sequence_facts();
        let visible_positions = self
            .sequence_visible()
            .into_iter()
            .map(|entry| entry.position_id)
            .collect::<HashSet<_>>();
        let mut visible = 0;
        for placement in historical {
            if visible_positions.contains(&placement.id) {
                visible += 1;
            }
            if placement.id == id {
                return Ok(visible);
            }
        }
        Err("unknown sequence position".to_owned())
    }

    pub fn text_capture(&self, index: usize) -> Result<Position, String> {
        self.require_kind(ContainerKind::Text)?;
        let visible = self
            .text_scalars()
            .into_iter()
            .filter(|scalar| scalar.visible)
            .collect::<Vec<_>>();
        if index > visible.len() {
            return Err("text index out of range".to_owned());
        }
        Ok(self.position(
            PositionKind::Text,
            index.checked_sub(1).map(|value| visible[value].id.clone()),
            None,
        ))
    }

    pub fn text_locate(&self, position: &Position) -> Result<usize, String> {
        self.require_position(position, PositionKind::Text)?;
        let Some(id) = position.id.as_deref() else {
            return Ok(0);
        };
        let mut visible = 0;
        for scalar in self.text_scalars() {
            visible += usize::from(scalar.visible);
            if scalar.id == id {
                return Ok(visible);
            }
        }
        Err("unknown text position".to_owned())
    }

    pub fn tree_capture(&self, parent: Option<&str>, index: usize) -> Result<Position, String> {
        self.require_kind(ContainerKind::Tree)?;
        let visible = self.tree_visible_children(parent);
        if index > visible.len() {
            return Err("tree index out of range".to_owned());
        }
        let id = index
            .checked_sub(1)
            .map(|value| visible[value].position_id.clone());
        Ok(self.position(PositionKind::Tree, id, parent.map(str::to_owned)))
    }

    pub fn tree_locate(&self, position: &Position) -> Result<(Option<String>, usize), String> {
        self.require_position(position, PositionKind::Tree)?;
        let parent = position.parent_node_id.as_deref();
        let Some(id) = position.id.as_deref() else {
            return Ok((parent.map(str::to_owned), 0));
        };
        let visible_positions = self
            .tree_visible_children(parent)
            .into_iter()
            .map(|entry| entry.position_id)
            .collect::<HashSet<_>>();
        let mut visible = 0;
        for placement in ordered(self.tree_placements(), parent) {
            if visible_positions.contains(&placement.id) {
                visible += 1;
            }
            if placement.id == id {
                return Ok((parent.map(str::to_owned), visible));
            }
        }
        Err("unknown tree position".to_owned())
    }

    pub fn position(
        &self,
        kind: PositionKind,
        id: Option<String>,
        parent_node_id: Option<String>,
    ) -> Position {
        Position {
            field: self.field.clone(),
            epoch: self.epoch.clone(),
            container_id: self.container_id.clone(),
            kind,
            id,
            parent_node_id,
        }
    }

    fn page<T: Clone>(
        &mut self,
        read_key: &str,
        values: &[T],
        num_items: usize,
        cursor: Option<&str>,
    ) -> Result<Page<T>, String> {
        self.require_open()?;
        if !(1..=MAX_PAGE_ITEMS).contains(&num_items) {
            return Err("numItems must be 1..64".to_owned());
        }
        if cursor.is_some_and(|value| value.len() > MAX_CURSOR_BYTES) {
            return Err("cursor must be at most 256 UTF-8 bytes".to_owned());
        }
        let offset = if let Some(token) = cursor {
            let saved = self
                .cursors
                .get(token)
                .ok_or_else(|| "cursor scope mismatch".to_owned())?;
            if saved.read_key != read_key {
                return Err("cursor scope mismatch".to_owned());
            }
            if saved.generation != self.generation {
                return Err("cursor snapshot is stale".to_owned());
            }
            saved.offset
        } else {
            0
        };
        let end = values.len().min(offset + num_items);
        if end == values.len() {
            return Ok(Page {
                page: values[offset..end].to_vec(),
                is_done: true,
                continue_cursor: String::new(),
            });
        }
        self.cursor_counter += 1;
        let token = format!("b{:x}:{:x}", self.handle_id, self.cursor_counter);
        self.cursors.insert(
            token.clone(),
            Cursor {
                read_key: read_key.to_owned(),
                generation: self.generation,
                offset: end,
            },
        );
        Ok(Page {
            page: values[offset..end].to_vec(),
            is_done: false,
            continue_cursor: token,
        })
    }

    fn sequence_facts(&self) -> (Vec<Placement>, HashMap<String, String>, HashSet<String>) {
        let placements = self.sequence_placements();
        let mut winners = HashMap::<String, &Placement>::new();
        for placement in placements.iter().filter(|placement| placement.emitted) {
            let replace = winners
                .get(&placement.item_id)
                .is_none_or(|prior| prior.priority < placement.priority);
            if replace {
                winners.insert(placement.item_id.clone(), placement);
            }
        }
        let winners = winners
            .into_iter()
            .map(|(item, placement)| (item, placement.id.clone()))
            .collect();
        let retracted = self
            .operations
            .iter()
            .filter_map(|item| match &item.operation {
                Operation::SequenceRetract { element_id, .. } if item.emitted => {
                    Some(element_id.clone())
                }
                _ => None,
            })
            .collect();
        (ordered(placements, None), winners, retracted)
    }

    fn sequence_placements(&self) -> Vec<Placement> {
        self.operations
            .iter()
            .filter_map(|item| match &item.operation {
                Operation::SequenceInsert {
                    id,
                    element_id,
                    after_position_id,
                    ..
                }
                | Operation::SequenceMove {
                    id,
                    element_id,
                    after_position_id,
                    ..
                } => Some(Placement {
                    id: id.clone(),
                    item_id: element_id.clone(),
                    after: after_position_id.clone(),
                    parent: None,
                    priority: item.priority.clone(),
                    emitted: item.emitted,
                }),
                _ => None,
            })
            .collect()
    }

    fn sequence_visible(&self) -> Vec<SequenceEntry> {
        let values = self
            .operations
            .iter()
            .filter_map(|item| match &item.operation {
                Operation::SequenceInsert {
                    element_id, value, ..
                } => Some((element_id.clone(), (value.clone(), item.emitted))),
                _ => None,
            })
            .collect::<HashMap<_, _>>();
        let (historical, winners, retracted) = self.sequence_facts();
        historical
            .into_iter()
            .filter_map(|placement| {
                (winners.get(&placement.item_id) == Some(&placement.id)
                    && !retracted.contains(&placement.item_id)
                    && values[&placement.item_id].1)
                    .then(|| SequenceEntry {
                        id: placement.item_id.clone(),
                        position_id: placement.id,
                        value: values[&placement.item_id].0.clone(),
                    })
            })
            .collect()
    }

    #[allow(clippy::items_after_statements, clippy::needless_pass_by_value)]
    fn text_scalars(&self) -> Vec<Scalar> {
        let retracted = self
            .operations
            .iter()
            .filter_map(|item| match &item.operation {
                Operation::TextRetract { scalar_ids, .. } if item.emitted => {
                    Some(scalar_ids.iter().cloned())
                }
                _ => None,
            })
            .flatten()
            .collect::<HashSet<_>>();
        let mut scalars = Vec::new();
        for item in &self.operations {
            if let Operation::TextInsert {
                id,
                after_scalar_id,
                text,
                ..
            } = &item.operation
            {
                let mut after = after_scalar_id.clone();
                for (offset, value) in text.chars().enumerate() {
                    let scalar_id = format!("{id}/{offset}");
                    scalars.push(Scalar {
                        id: scalar_id.clone(),
                        value,
                        after,
                        priority: item.priority.clone(),
                        visible: item.emitted && !retracted.contains(&scalar_id),
                    });
                    after = Some(scalar_id);
                }
            }
        }
        let mut by_anchor = HashMap::<Option<String>, Vec<Scalar>>::new();
        for scalar in scalars {
            by_anchor
                .entry(scalar.after.clone())
                .or_default()
                .push(scalar);
        }
        for values in by_anchor.values_mut() {
            values.sort_by(|left, right| right.priority.cmp(&left.priority));
        }
        fn visit(
            anchor: Option<String>,
            by_anchor: &HashMap<Option<String>, Vec<Scalar>>,
            result: &mut Vec<Scalar>,
        ) {
            for scalar in by_anchor.get(&anchor).into_iter().flatten() {
                result.push(scalar.clone());
                visit(Some(scalar.id.clone()), by_anchor, result);
            }
        }
        let mut result = Vec::new();
        visit(None, &by_anchor, &mut result);
        result
    }

    fn tree_placements(&self) -> Vec<Placement> {
        self.operations
            .iter()
            .filter_map(|item| match &item.operation {
                Operation::TreeInsert {
                    id,
                    node_id,
                    parent_node_id,
                    after_position_id,
                    ..
                }
                | Operation::TreeMove {
                    id,
                    node_id,
                    parent_node_id,
                    after_position_id,
                    ..
                } => Some(Placement {
                    id: id.clone(),
                    item_id: node_id.clone(),
                    after: after_position_id.clone(),
                    parent: parent_node_id.clone(),
                    priority: item.priority.clone(),
                    emitted: item.emitted,
                }),
                _ => None,
            })
            .collect()
    }

    fn tree_selected(&self) -> HashMap<String, String> {
        let placements = self.tree_placements();
        let mut selected = HashMap::<String, &Placement>::new();
        for placement in placements.iter().filter(|placement| placement.emitted) {
            if selected
                .get(&placement.item_id)
                .is_none_or(|prior| prior.priority < placement.priority)
            {
                selected.insert(placement.item_id.clone(), placement);
            }
        }
        selected
            .into_iter()
            .map(|(node, placement)| (node, placement.id.clone()))
            .collect()
    }

    fn tree_hidden(&self, selected: &HashMap<String, String>) -> HashSet<String> {
        let placements = self
            .tree_placements()
            .into_iter()
            .map(|placement| (placement.id.clone(), placement))
            .collect::<HashMap<_, _>>();
        let retracted = self
            .operations
            .iter()
            .filter_map(|item| match &item.operation {
                Operation::TreeRetract { node_id, .. } if item.emitted => Some(node_id.clone()),
                _ => None,
            })
            .collect::<HashSet<_>>();
        let mut hidden = HashSet::new();
        for node in selected.keys() {
            let mut cursor = Some(node.as_str());
            let mut seen = HashSet::new();
            while let Some(current) = cursor.filter(|value| seen.insert((*value).to_owned())) {
                if retracted.contains(current) {
                    hidden.insert(node.clone());
                    break;
                }
                cursor = selected
                    .get(current)
                    .and_then(|id| placements.get(id))
                    .and_then(|placement| placement.parent.as_deref());
            }
        }
        hidden
    }

    fn tree_visible_children(&self, parent: Option<&str>) -> Vec<TreeEntry> {
        let selected = self.tree_selected();
        let hidden = self.tree_hidden(&selected);
        let origins = self
            .operations
            .iter()
            .filter_map(|item| match &item.operation {
                Operation::TreeInsert { node_id, value, .. } => {
                    Some((node_id.clone(), (value.clone(), item.emitted)))
                }
                _ => None,
            })
            .collect::<HashMap<_, _>>();
        let visible = self.materialized_children(parent);
        ordered(self.tree_placements(), parent)
            .into_iter()
            .filter_map(|placement| {
                (selected.get(&placement.item_id) == Some(&placement.id)
                    && !hidden.contains(&placement.item_id)
                    && visible.contains(&placement.item_id)
                    && origins[&placement.item_id].1)
                    .then(|| TreeEntry {
                        id: placement.item_id.clone(),
                        parent_node_id: placement.parent,
                        position_id: placement.id,
                        value: origins[&placement.item_id].0.clone(),
                    })
            })
            .collect()
    }

    fn tree_nodes(&self) -> Vec<String> {
        self.operations
            .iter()
            .filter_map(|item| match &item.operation {
                Operation::TreeInsert { node_id, .. } => Some(node_id.clone()),
                _ => None,
            })
            .collect()
    }

    fn text_marks(&self, scalar_id: &str) -> Vec<TextMark> {
        let retracts = self
            .operations
            .iter()
            .filter(|fact| fact.emitted)
            .filter_map(|fact| match &fact.operation {
                Operation::TextMarkRetract {
                    scalar_ids, key, ..
                } if scalar_ids.iter().any(|id| id == scalar_id) => {
                    Some((key.as_str(), &fact.priority))
                }
                _ => None,
            })
            .collect::<Vec<_>>();
        let mut winners = HashMap::<String, (&Located, String, CanonicalValue)>::new();
        for fact in self.operations.iter().filter(|fact| fact.emitted) {
            let Operation::TextMarkAssign {
                id,
                scalar_ids,
                key,
                value,
                ..
            } = &fact.operation
            else {
                continue;
            };
            if !scalar_ids.iter().any(|id| id == scalar_id)
                || retracts.iter().any(|(retracted_key, priority)| {
                    *retracted_key == key && *priority > &fact.priority
                })
            {
                continue;
            }
            if winners
                .get(key)
                .is_none_or(|(prior, ..)| prior.priority < fact.priority)
            {
                winners.insert(key.clone(), (fact, id.clone(), value.clone()));
            }
        }
        let mut result = winners
            .into_iter()
            .map(|(key, (_, operation_id, value))| TextMark {
                key,
                operation_id,
                value,
            })
            .collect::<Vec<_>>();
        result.sort_by(|left, right| left.key.as_bytes().cmp(right.key.as_bytes()));
        result
    }

    fn expected_container(&self) -> &serde_json::Value {
        &self.materialized[&self.container_id]
    }

    /// The nodes the engine actually placed under `parent`. Selection alone is not enough: cycle
    /// breaking can move a node away from the parent its own winning placement names, and a
    /// placement that still resolves locally must then contribute no visible child.
    fn materialized_children(&self, parent: Option<&str>) -> Vec<String> {
        fn ids(nodes: &serde_json::Value) -> Vec<String> {
            nodes
                .as_array()
                .map(|items| {
                    items
                        .iter()
                        .filter_map(|node| node.get("id")?.as_str().map(str::to_owned))
                        .collect()
                })
                .unwrap_or_default()
        }
        fn find<'a>(nodes: &'a serde_json::Value, parent: &str) -> Option<&'a serde_json::Value> {
            for node in nodes.as_array()? {
                if node.get("id").and_then(serde_json::Value::as_str) == Some(parent) {
                    return node.get("children");
                }
                if let Some(children) = node.get("children") {
                    if let Some(found) = find(children, parent) {
                        return Some(found);
                    }
                }
            }
            None
        }
        let Some(roots) = self.expected_container().get("roots") else {
            return Vec::new();
        };
        match parent {
            None => ids(roots),
            Some(parent) => find(roots, parent).map(ids).unwrap_or_default(),
        }
    }

    fn require_position(&self, position: &Position, kind: PositionKind) -> Result<(), String> {
        self.require_open()?;
        if position.field != self.field
            || position.epoch != self.epoch
            || position.container_id != self.container_id
            || position.kind != kind
        {
            return Err("position belongs to another field, epoch, container, or kind".to_owned());
        }
        Ok(())
    }

    fn require_kind(&self, kind: ContainerKind) -> Result<(), String> {
        self.require_open()?;
        if self.scenario.containers[0].kind != kind {
            return Err("container kind mismatch".to_owned());
        }
        Ok(())
    }

    fn require_open(&self) -> Result<(), String> {
        if self.closed {
            Err("field is closed".to_owned())
        } else {
            Ok(())
        }
    }
}

fn locate(scenario: &Scenario, delivery: &[String]) -> Result<Vec<Located>, String> {
    let by_id = scenario
        .groups
        .iter()
        .map(|group| (group.id.as_str(), group))
        .collect::<HashMap<_, _>>();
    let mut heights = HashMap::<&str, usize>::new();
    while heights.len() < scenario.groups.len() {
        let mut changed = false;
        for group in &scenario.groups {
            if heights.contains_key(group.id.as_str()) {
                continue;
            }
            let dependencies = group
                .dependency_group_ids
                .iter()
                .map(|dependency| heights.get(dependency.as_str()).copied())
                .collect::<Option<Vec<_>>>();
            if let Some(dependencies) = dependencies {
                heights.insert(
                    group.id.as_str(),
                    dependencies.into_iter().max().map_or(0, |value| value + 1),
                );
                changed = true;
            }
        }
        if !changed {
            return Err("dependency cycle".to_owned());
        }
    }
    let delivered = delivery.iter().map(String::as_str).collect::<HashSet<_>>();
    let mut reachable = HashSet::new();
    loop {
        let prior = reachable.len();
        for group in &scenario.groups {
            if delivered.contains(group.id.as_str())
                && group
                    .dependency_group_ids
                    .iter()
                    .all(|dependency| reachable.contains(dependency.as_str()))
            {
                reachable.insert(group.id.as_str());
            }
        }
        if reachable.len() == prior {
            break;
        }
    }
    let mut controls = HashMap::<&str, (&Operation, Priority)>::new();
    for group in scenario
        .groups
        .iter()
        .filter(|group| reachable.contains(group.id.as_str()))
    {
        for operation in &group.operations {
            if let Operation::GroupVisibilityAssign { group_id, .. } = operation {
                let priority = operation_priority(group, operation, heights[group.id.as_str()]);
                if controls
                    .get(group_id.as_str())
                    .is_none_or(|(_, prior)| *prior < priority)
                {
                    controls.insert(group_id, (operation, priority));
                }
            }
        }
    }
    let mut result = Vec::new();
    for group in scenario
        .groups
        .iter()
        .filter(|group| reachable.contains(group.id.as_str()))
    {
        if group
            .operations
            .iter()
            .all(|operation| matches!(operation, Operation::GroupVisibilityAssign { .. }))
        {
            continue;
        }
        let emitted = !matches!(
            controls.get(group.id.as_str()),
            Some((Operation::GroupVisibilityAssign { visible: false, .. }, _))
        );
        for operation in &group.operations {
            if !matches!(operation, Operation::GroupVisibilityAssign { .. }) {
                result.push(Located {
                    operation: operation.clone(),
                    priority: operation_priority(group, operation, heights[group.id.as_str()]),
                    emitted,
                });
            }
        }
    }
    drop(by_id);
    Ok(result)
}

fn operation_priority(group: &Group, operation: &Operation, height: usize) -> Priority {
    Priority(
        height,
        group.actor_id.clone(),
        group.counter.parse().expect("validated counter"),
        operation
            .id()
            .rsplit(':')
            .next()
            .expect("operation ordinal")
            .parse()
            .expect("validated ordinal"),
    )
}

#[allow(clippy::items_after_statements, clippy::needless_pass_by_value)]
fn ordered(placements: Vec<Placement>, parent: Option<&str>) -> Vec<Placement> {
    let mut by_anchor = HashMap::<Option<String>, Vec<Placement>>::new();
    for placement in placements {
        if placement.parent.as_deref() != parent {
            continue;
        }
        by_anchor
            .entry(placement.after.clone())
            .or_default()
            .push(placement);
    }
    for values in by_anchor.values_mut() {
        values.sort_by(|left, right| right.priority.cmp(&left.priority));
    }
    fn visit(
        anchor: Option<String>,
        by_anchor: &HashMap<Option<String>, Vec<Placement>>,
        seen: &mut HashSet<String>,
        result: &mut Vec<Placement>,
    ) {
        for placement in by_anchor.get(&anchor).into_iter().flatten() {
            if !seen.insert(placement.id.clone()) {
                continue;
            }
            result.push(placement.clone());
            visit(Some(placement.id.clone()), by_anchor, seen, result);
            seen.remove(&placement.id);
        }
    }
    let mut result = Vec::new();
    visit(None, &by_anchor, &mut HashSet::new(), &mut result);
    result
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryCause {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub code: Option<String>,
    pub message: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(rename_all = "camelCase")]
pub enum GroupRejectionCode {
    IdentityConflict,
    StaleEpoch,
    LimitExceeded,
    DependencyRejected,
    DependencyExcluded,
    InvalidGroup,
    BundleRejected,
}

#[derive(Clone, Debug, Eq, PartialEq, serde::Deserialize, serde::Serialize)]
#[serde(deny_unknown_fields)]
pub struct RecoveryGroup {
    pub id: String,
    pub dependencies: Vec<String>,
    pub bytes: String,
    pub value: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Lifecycle {
    Ready,
    Closed,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Status {
    pub lifecycle: Lifecycle,
    pub dirty: bool,
    pub error: Option<RecoveryCause>,
    pub refused: usize,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct Refusal {
    pub id: String,
    pub code: GroupRejectionCode,
    pub cause: RecoveryCause,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct RefusalId {
    pub field: String,
    pub epoch: String,
    pub id: String,
}

#[derive(Clone, Debug)]
struct RefusalCursor {
    generation: usize,
    offset: usize,
}

type StatusListener = Box<dyn FnMut(&Status)>;
type ValueListener = Box<dyn FnMut()>;

pub struct RecoverySubject {
    field: String,
    epoch: String,
    groups: HashMap<String, RecoveryGroup>,
    authored: Vec<String>,
    pending: HashSet<String>,
    refusals: HashMap<String, Refusal>,
    transient: HashMap<String, RecoveryCause>,
    local_error: Option<RecoveryCause>,
    next_local_write_failure: Option<RecoveryCause>,
    reoffers: Vec<RecoveryGroup>,
    status_listeners: HashMap<usize, StatusListener>,
    value_listeners: HashMap<usize, ValueListener>,
    next_listener: usize,
    next_sequence: usize,
    locally_durable: usize,
    refusal_generation: usize,
    refusal_cursors: HashMap<String, RefusalCursor>,
    next_refusal_cursor: usize,
    closed: bool,
}

impl RecoverySubject {
    pub fn new(field: String, epoch: String) -> Self {
        Self {
            field,
            epoch,
            groups: HashMap::new(),
            authored: Vec::new(),
            pending: HashSet::new(),
            refusals: HashMap::new(),
            transient: HashMap::new(),
            local_error: None,
            next_local_write_failure: None,
            reoffers: Vec::new(),
            status_listeners: HashMap::new(),
            value_listeners: HashMap::new(),
            next_listener: 0,
            next_sequence: 0,
            locally_durable: 0,
            refusal_generation: 0,
            refusal_cursors: HashMap::new(),
            next_refusal_cursor: 0,
            closed: false,
        }
    }

    pub fn reopen(&self) -> Result<Self, String> {
        self.require_open()?;
        Ok(Self {
            field: self.field.clone(),
            epoch: self.epoch.clone(),
            groups: self.groups.clone(),
            authored: self.authored.clone(),
            pending: self.pending.clone(),
            refusals: self.refusals.clone(),
            transient: self.transient.clone(),
            local_error: self.local_error.clone(),
            next_local_write_failure: self.next_local_write_failure.clone(),
            reoffers: Vec::new(),
            status_listeners: HashMap::new(),
            value_listeners: HashMap::new(),
            next_listener: 0,
            next_sequence: self.next_sequence,
            locally_durable: self.locally_durable,
            refusal_generation: self.refusal_generation,
            refusal_cursors: HashMap::new(),
            next_refusal_cursor: 0,
            closed: false,
        })
    }

    pub fn status(&self) -> Status {
        Status {
            lifecycle: if self.closed {
                Lifecycle::Closed
            } else {
                Lifecycle::Ready
            },
            dirty: !self.pending.is_empty(),
            error: self.current_error(),
            refused: self.refusals.len(),
        }
    }

    pub fn subscribe_status(&mut self, mut listener: impl FnMut(&Status) + 'static) -> usize {
        let status = self.status();
        catch_unwind(AssertUnwindSafe(|| listener(&status))).ok();
        self.next_listener += 1;
        let id = self.next_listener;
        if !self.closed {
            self.status_listeners.insert(id, Box::new(listener));
        }
        id
    }

    pub fn unsubscribe_status(&mut self, id: usize) {
        self.status_listeners.remove(&id);
    }

    pub fn subscribe_value(&mut self, listener: impl FnMut() + 'static) -> Result<usize, String> {
        self.require_open()?;
        self.next_listener += 1;
        let id = self.next_listener;
        self.value_listeners.insert(id, Box::new(listener));
        Ok(id)
    }

    pub fn unsubscribe_value(&mut self, id: usize) {
        self.value_listeners.remove(&id);
    }

    pub fn listener_counts(&self) -> (usize, usize) {
        (self.status_listeners.len(), self.value_listeners.len())
    }

    pub fn author(&mut self, group: RecoveryGroup) -> Result<usize, String> {
        self.require_open()?;
        if !self.refusals.is_empty() {
            return Err("remove retained refusals before authoring".to_owned());
        }
        if self.groups.contains_key(&group.id)
            || group
                .dependencies
                .iter()
                .any(|dependency| !self.groups.contains_key(dependency))
        {
            return Err("invalid group identity or dependency".to_owned());
        }
        self.next_sequence += 1;
        self.locally_durable = self.next_sequence;
        self.pending.insert(group.id.clone());
        self.authored.push(group.id.clone());
        self.groups.insert(group.id.clone(), group);
        self.publish(true);
        Ok(self.next_sequence)
    }

    pub fn flush_fence(&self) -> Result<usize, String> {
        self.require_open()?;
        Ok(self.next_sequence)
    }

    pub fn flush_complete(&mut self, fence: usize) -> Result<(), String> {
        self.require_open()?;
        if fence > self.locally_durable {
            return Err("invalid flush fence".to_owned());
        }
        if let Some(cause) = self.next_local_write_failure.take() {
            self.local_error = Some(cause.clone());
            self.publish(false);
            return Err(cause.message);
        }
        if self.local_error.take().is_some() {
            self.publish(false);
        }
        Ok(())
    }

    pub fn inject_local_write_failure(&mut self, cause: RecoveryCause) -> Result<(), String> {
        self.require_open()?;
        self.next_local_write_failure = Some(cause.bounded());
        Ok(())
    }

    pub fn inject_transient(&mut self, id: &str, cause: RecoveryCause) -> Result<(), String> {
        self.require_pending(id)?;
        self.transient.insert(id.to_owned(), cause.bounded());
        self.publish(false);
        Ok(())
    }

    pub fn inject_writable(&mut self) -> Result<(), String> {
        self.require_open()?;
        self.reoffers = self
            .authored
            .iter()
            .filter(|id| self.pending.contains(*id))
            .map(|id| self.groups[id].clone())
            .collect();
        self.transient.clear();
        self.local_error = None;
        self.next_local_write_failure = None;
        self.publish(false);
        Ok(())
    }

    pub fn take_reoffers(&mut self) -> Result<Vec<RecoveryGroup>, String> {
        self.require_open()?;
        Ok(std::mem::take(&mut self.reoffers))
    }

    pub fn inject_terminal(
        &mut self,
        id: &str,
        code: GroupRejectionCode,
        cause: &RecoveryCause,
    ) -> Result<(), String> {
        self.require_pending(id)?;
        let mut refused = HashSet::from([id.to_owned()]);
        loop {
            let prior = refused.len();
            for candidate in &self.pending {
                if self.groups[candidate]
                    .dependencies
                    .iter()
                    .any(|dependency| refused.contains(dependency))
                {
                    refused.insert(candidate.clone());
                }
            }
            if refused.len() == prior {
                break;
            }
        }
        for refused_id in refused {
            self.pending.remove(&refused_id);
            self.transient.remove(&refused_id);
            let refusal_code = if refused_id == id {
                code
            } else {
                GroupRejectionCode::DependencyRejected
            };
            self.refusals.insert(
                refused_id.clone(),
                Refusal {
                    id: refused_id,
                    code: refusal_code,
                    cause: cause.clone().bounded(),
                },
            );
        }
        self.refusal_generation += 1;
        self.publish(false);
        Ok(())
    }

    pub fn refusal_id(&self, id: &str) -> RefusalId {
        RefusalId {
            field: self.field.clone(),
            epoch: self.epoch.clone(),
            id: id.to_owned(),
        }
    }

    pub fn refusal_get(&self, id: &RefusalId) -> Result<Option<Refusal>, String> {
        self.require_open()?;
        self.require_refusal_scope(id)?;
        Ok(self.refusals.get(&id.id).cloned())
    }

    pub fn refusal_list(
        &mut self,
        num_items: usize,
        cursor: Option<&str>,
    ) -> Result<Page<Refusal>, String> {
        self.require_open()?;
        if !(1..=MAX_PAGE_ITEMS).contains(&num_items) {
            return Err(format!("numItems must be between 1 and {MAX_PAGE_ITEMS}"));
        }
        let offset = if let Some(token) = cursor {
            if token.len() > MAX_CURSOR_BYTES {
                return Err(format!("cursor exceeds {MAX_CURSOR_BYTES} bytes"));
            }
            let decoded = self
                .refusal_cursors
                .get(token)
                .ok_or_else(|| "cursor scope mismatch".to_owned())?;
            if decoded.generation != self.refusal_generation {
                return Err("cursor is stale".to_owned());
            }
            decoded.offset
        } else {
            0
        };
        let ordered = self.ordered_refusals();
        if offset > ordered.len() {
            return Err("cursor is stale".to_owned());
        }
        let end = offset.saturating_add(num_items).min(ordered.len());
        let page = ordered[offset..end].to_vec();
        let is_done = end == ordered.len();
        let continue_cursor = if is_done {
            String::new()
        } else {
            self.next_refusal_cursor += 1;
            let token = format!("r{}", self.next_refusal_cursor);
            self.refusal_cursors.insert(
                token.clone(),
                RefusalCursor {
                    generation: self.refusal_generation,
                    offset: end,
                },
            );
            token
        };
        Ok(Page {
            page,
            is_done,
            continue_cursor,
        })
    }

    pub fn refusal_remove(&mut self, id: &RefusalId) -> Result<(), String> {
        self.require_open()?;
        self.require_refusal_scope(id)?;
        if !self.refusals.contains_key(&id.id) {
            return Ok(());
        }
        if self.refusals.keys().any(|candidate| {
            self.groups[candidate]
                .dependencies
                .iter()
                .any(|dependency| dependency == &id.id)
        }) {
            return Err("remove refusal descendants first".to_owned());
        }
        self.refusals.remove(&id.id);
        self.pending.remove(&id.id);
        self.transient.remove(&id.id);
        self.groups.remove(&id.id);
        self.authored.retain(|candidate| candidate != &id.id);
        self.refusal_generation += 1;
        self.publish(true);
        Ok(())
    }

    pub fn materialized(&self) -> Result<Vec<String>, String> {
        self.require_open()?;
        Ok(self
            .authored
            .iter()
            .filter_map(|id| self.groups.get(id).map(|group| group.value.clone()))
            .collect())
    }

    pub fn close(&mut self) -> Result<(), String> {
        if self.closed {
            return Ok(());
        }
        let fence = self.flush_fence()?;
        let flush = self.flush_complete(fence);
        self.closed = true;
        self.publish(false);
        self.status_listeners.clear();
        self.value_listeners.clear();
        flush
    }

    fn ordered_refusals(&self) -> Vec<Refusal> {
        let mut remaining = self.refusals.keys().cloned().collect::<HashSet<_>>();
        let mut result = Vec::with_capacity(remaining.len());
        while !remaining.is_empty() {
            let removable = remaining
                .iter()
                .filter(|id| {
                    !remaining.iter().any(|candidate| {
                        self.groups[candidate]
                            .dependencies
                            .iter()
                            .any(|dependency| dependency == *id)
                    })
                })
                .max_by(|left, right| left.as_bytes().cmp(right.as_bytes()))
                .expect("refusal graph is acyclic")
                .clone();
            remaining.remove(&removable);
            result.push(self.refusals[&removable].clone());
        }
        result
    }

    fn current_error(&self) -> Option<RecoveryCause> {
        self.authored
            .iter()
            .find_map(|id| self.transient.get(id).cloned())
            .or_else(|| self.local_error.clone())
    }

    fn publish(&mut self, value_changed: bool) {
        if value_changed {
            for listener in self.value_listeners.values_mut() {
                catch_unwind(AssertUnwindSafe(listener)).ok();
            }
        }
        let status = self.status();
        for listener in self.status_listeners.values_mut() {
            catch_unwind(AssertUnwindSafe(|| listener(&status))).ok();
        }
    }

    fn require_refusal_scope(&self, id: &RefusalId) -> Result<(), String> {
        if id.field != self.field || id.epoch != self.epoch {
            return Err("refusal identity scope mismatch".to_owned());
        }
        Ok(())
    }

    fn require_pending(&self, id: &str) -> Result<(), String> {
        self.require_open()?;
        if !self.pending.contains(id) {
            return Err("group is not pending".to_owned());
        }
        Ok(())
    }

    fn require_open(&self) -> Result<(), String> {
        if self.closed {
            Err("field is closed".to_owned())
        } else {
            Ok(())
        }
    }
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WriterGroup {
    pub id: String,
    pub operation_id: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WriterVisibilityGroup {
    pub id: String,
    pub operation_id: String,
    pub target_group_id: String,
    pub visible: bool,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum StoredWriterKind {
    Ordinary,
    Visibility,
}

#[derive(Clone, Debug)]
struct StoredWriterGroup {
    actor_id: String,
    counter: u64,
    kind: StoredWriterKind,
    body_hex: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WriterRecordBytes {
    pub bytes_hex: String,
    pub byte_length: usize,
    pub checksum: String,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
enum WriterCounterState {
    Next(u64),
    Exhausted,
}

#[derive(Clone, Debug, Eq, PartialEq)]
struct DecodedWriterRecord {
    actor_id: String,
    next_counter: WriterCounterState,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WriterEnvelope {
    pub id: String,
    pub group_id: String,
    pub body_hex: String,
    pub byte_length: usize,
    pub sha256: String,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct WriterCrashSnapshot {
    pub writers: usize,
    pub next_counter: Option<String>,
    pub writer_records: Vec<WriterRecordBytes>,
    pub group_ids: Vec<String>,
    pub envelopes: Vec<WriterEnvelope>,
}

#[derive(Clone, Debug)]
struct WriterIdentityState {
    field: String,
    epoch: String,
    next_writer_key: u64,
    entropy_draws: Vec<String>,
    entropy_index: usize,
    writers: HashMap<u64, WriterRecordBytes>,
    groups: HashMap<String, StoredWriterGroup>,
    outbox: HashMap<String, WriterEnvelope>,
}

#[derive(Debug)]
pub struct WriterIdentityStore {
    state: Rc<RefCell<WriterIdentityState>>,
    leases: Rc<RefCell<HashSet<u64>>>,
}

impl WriterIdentityStore {
    pub fn new(field: String, epoch: String, entropy_draws: Vec<String>) -> Self {
        Self {
            state: Rc::new(RefCell::new(WriterIdentityState {
                field,
                epoch,
                next_writer_key: 0,
                entropy_draws,
                entropy_index: 0,
                writers: HashMap::new(),
                groups: HashMap::new(),
                outbox: HashMap::new(),
            })),
            leases: Rc::new(RefCell::new(HashSet::new())),
        }
    }

    pub fn open(&self) -> Result<WriterIdentityHandle, String> {
        self.require_healthy()?;
        let reusable = {
            let state = self.state.borrow();
            let leases = self.leases.borrow();
            state
                .writers
                .keys()
                .filter(|key| !leases.contains(key))
                .min()
                .copied()
        };
        let key = match reusable {
            Some(key) => key,
            None => self.create_writer()?,
        };
        self.leases.borrow_mut().insert(key);
        Ok(WriterIdentityHandle {
            state: Rc::clone(&self.state),
            leases: Rc::clone(&self.leases),
            key,
            closed: false,
        })
    }

    pub fn open_same_writer(
        &self,
        handle: &WriterIdentityHandle,
    ) -> Result<WriterIdentityHandle, String> {
        self.require_healthy()?;
        if !Rc::ptr_eq(&self.state, &handle.state) {
            return Err("writer handle belongs to another store".to_owned());
        }
        if self.leases.borrow().contains(&handle.key) {
            return Err("writer slot is already open".to_owned());
        }
        if !self.state.borrow().writers.contains_key(&handle.key) {
            return Err("writer identity is unknown".to_owned());
        }
        self.leases.borrow_mut().insert(handle.key);
        Ok(WriterIdentityHandle {
            state: Rc::clone(&self.state),
            leases: Rc::clone(&self.leases),
            key: handle.key,
            closed: false,
        })
    }

    pub fn reopen(&self) -> Result<Self, String> {
        self.require_healthy()?;
        Ok(Self {
            state: Rc::new(RefCell::new(self.state.borrow().clone())),
            leases: Rc::new(RefCell::new(HashSet::new())),
        })
    }

    pub fn set_counter_for_test(&self, handle: &WriterIdentityHandle, counter: u64) {
        let actor_id = decode_writer_record(&self.state.borrow().writers[&handle.key])
            .expect("test handle writer")
            .actor_id;
        self.state.borrow_mut().writers.insert(
            handle.key,
            encode_writer_record(&DecodedWriterRecord {
                actor_id,
                next_counter: WriterCounterState::Next(counter),
            }),
        );
    }

    pub fn accept_external(&self, group: &WriterGroup, body_hex: &str) -> &'static str {
        let mut state = self.state.borrow_mut();
        if let Some(prior) = state.groups.get(&group.id) {
            return if prior.body_hex == body_hex {
                "duplicate"
            } else {
                "identityConflict"
            };
        }
        state.groups.insert(
            group.id.clone(),
            StoredWriterGroup {
                actor_id: group.id.split(':').next().unwrap().to_owned(),
                counter: group
                    .id
                    .split(':')
                    .nth(1)
                    .unwrap()
                    .parse()
                    .expect("canonical group counter"),
                kind: StoredWriterKind::Ordinary,
                body_hex: body_hex.to_owned(),
            },
        );
        "accepted"
    }

    pub fn corrupt_for_test(&self) {
        let mut state = self.state.borrow_mut();
        let key = *state
            .writers
            .keys()
            .min()
            .expect("writer record is required");
        let record = state.writers.get_mut(&key).unwrap();
        record.bytes_hex.replace_range(
            0..1,
            if record.bytes_hex.starts_with('0') {
                "1"
            } else {
                "0"
            },
        );
    }

    pub fn corrupt_version_for_test(&self) {
        let mut state = self.state.borrow_mut();
        let key = *state
            .writers
            .keys()
            .min()
            .expect("writer record is required");
        let record = state.writers.get_mut(&key).unwrap();
        let mut bytes = decode_hex(&record.bytes_hex).expect("valid test record");
        bytes[0] = 2;
        *record = WriterRecordBytes {
            bytes_hex: encode_hex(&bytes),
            byte_length: bytes.len(),
            checksum: format!("{:08x}", crc32(&bytes)),
        };
    }

    pub fn lose_writer_record_for_test(&self) -> Result<(), String> {
        let mut state = self.state.borrow_mut();
        if state.outbox.is_empty() {
            return Err("unresolved envelope is required".to_owned());
        }
        state.writers.clear();
        drop(state);
        self.leases.borrow_mut().clear();
        Ok(())
    }

    pub fn evict(&self, entropy_draws: Vec<String>) -> Self {
        let state = self.state.borrow();
        Self::new(state.field.clone(), state.epoch.clone(), entropy_draws)
    }

    pub fn restore(&self, epoch: String, entropy_draws: Vec<String>) -> Result<Self, String> {
        let state = self.state.borrow();
        let current = canonical_writer_epoch(&state.epoch)?;
        let restored = canonical_writer_epoch(&epoch)?;
        if restored <= current {
            return Err("restore epoch must advance as canonical u64".to_owned());
        }
        Ok(Self::new(state.field.clone(), epoch, entropy_draws))
    }

    pub fn epoch(&self) -> String {
        self.state.borrow().epoch.clone()
    }

    pub fn crash_at(&self, boundary: &str, envelope: WriterEnvelope) -> Result<Self, String> {
        let boundaries = [
            "writerCreate.beforeCommit",
            "writerCreate.afterCommit",
            "counterReserve.beforeCommit",
            "counterReserve.afterCommit",
            "groupPublish.afterGroupWrite",
            "groupPublish.afterEnvelopeWrite",
            "groupPublish.afterCommit",
        ];
        if !boundaries.contains(&boundary) {
            return Err("unknown writer crash boundary".to_owned());
        }
        if !self.state.borrow().writers.is_empty() {
            return Err("crash fixture starts from an empty store".to_owned());
        }
        if boundary == "writerCreate.beforeCommit" {
            return self.reopen();
        }
        let key = self.create_writer()?;
        if boundary == "writerCreate.afterCommit" || boundary == "counterReserve.beforeCommit" {
            return self.reopen();
        }
        let group = reserve_from_state(&mut self.state.borrow_mut(), key)?;
        if boundary == "counterReserve.afterCommit"
            || boundary == "groupPublish.afterGroupWrite"
            || boundary == "groupPublish.afterEnvelopeWrite"
        {
            return self.reopen();
        }
        if envelope.group_id != group.id {
            return Err("envelope group identity is invalid".to_owned());
        }
        let actor_id = decode_writer_record(&self.state.borrow().writers[&key])?.actor_id;
        let counter = group
            .id
            .split(':')
            .nth(1)
            .unwrap()
            .parse()
            .expect("reserved counter");
        let mut state = self.state.borrow_mut();
        state.groups.insert(
            group.id,
            StoredWriterGroup {
                actor_id,
                counter,
                kind: StoredWriterKind::Ordinary,
                body_hex: envelope.body_hex.clone(),
            },
        );
        state.outbox.insert(envelope.id.clone(), envelope);
        drop(state);
        self.reopen()
    }

    pub fn snapshot(&self) -> WriterCrashSnapshot {
        let state = self.state.borrow();
        let mut group_ids: Vec<_> = state.groups.keys().cloned().collect();
        group_ids.sort();
        let mut envelopes: Vec<_> = state.outbox.values().cloned().collect();
        envelopes.sort_by(|left, right| left.id.cmp(&right.id));
        let mut writer_records: Vec<_> = state.writers.iter().collect();
        writer_records.sort_by_key(|(key, _)| **key);
        let next_counter = writer_records.first().and_then(|(_, record)| {
            decode_writer_record(record)
                .ok()
                .map(|decoded| match decoded.next_counter {
                    WriterCounterState::Next(counter) => counter.to_string(),
                    WriterCounterState::Exhausted => "exhausted".to_owned(),
                })
        });
        WriterCrashSnapshot {
            writers: state.writers.len(),
            next_counter,
            writer_records: writer_records
                .into_iter()
                .map(|(_, record)| record.clone())
                .collect(),
            group_ids,
            envelopes,
        }
    }

    fn create_writer(&self) -> Result<u64, String> {
        let mut state = self.state.borrow_mut();
        let mut actor_id = None;
        for _ in 0..16 {
            let actor = state
                .entropy_draws
                .get(state.entropy_index)
                .ok_or_else(|| "actor entropy exhausted".to_owned())?
                .clone();
            state.entropy_index += 1;
            if actor.len() != 32
                || !actor
                    .bytes()
                    .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
            {
                return Err("actor entropy exhausted".to_owned());
            }
            if actor != "0".repeat(32) {
                actor_id = Some(actor);
                break;
            }
        }
        let actor_id = actor_id.ok_or_else(|| "actor entropy exhausted".to_owned())?;
        let key = state.next_writer_key;
        state.next_writer_key += 1;
        state.writers.insert(
            key,
            encode_writer_record(&DecodedWriterRecord {
                actor_id,
                next_counter: WriterCounterState::Next(0),
            }),
        );
        Ok(key)
    }

    fn require_healthy(&self) -> Result<(), String> {
        let state = self.state.borrow();
        let actors: HashSet<_> = state
            .writers
            .values()
            .map(decode_writer_record)
            .collect::<Result<Vec<_>, _>>()?
            .into_iter()
            .map(|record| record.actor_id)
            .collect();
        for envelope in state.outbox.values() {
            let actor_id = envelope.group_id.split(':').next().unwrap();
            if !actors.contains(actor_id) {
                return Err("writer state is corrupt".to_owned());
            }
        }
        Ok(())
    }
}

#[derive(Debug)]
pub struct WriterIdentityHandle {
    state: Rc<RefCell<WriterIdentityState>>,
    leases: Rc<RefCell<HashSet<u64>>>,
    key: u64,
    closed: bool,
}

impl WriterIdentityHandle {
    pub fn author_ordinary(&mut self) -> Result<WriterGroup, String> {
        self.author(StoredWriterKind::Ordinary, "00")
    }

    pub fn author_ordinary_with_body(&mut self, body_hex: &str) -> Result<WriterGroup, String> {
        self.author(StoredWriterKind::Ordinary, body_hex)
    }

    pub fn group_visibility_assign(
        &mut self,
        target_group_id: &str,
        visible: bool,
    ) -> Result<WriterVisibilityGroup, String> {
        self.require_open()?;
        {
            let state = self.state.borrow();
            let writer = decode_writer_record(&state.writers[&self.key])?;
            let target = state
                .groups
                .get(target_group_id)
                .ok_or_else(|| "visibility target must be a prior ordinary group".to_owned())?;
            if target.kind != StoredWriterKind::Ordinary {
                return Err("visibility target must be a prior ordinary group".to_owned());
            }
            if target.actor_id != writer.actor_id {
                return Err("target group belongs to another actor".to_owned());
            }
            if let WriterCounterState::Next(next_counter) = writer.next_counter {
                if target.counter >= next_counter {
                    return Err("visibility target must be a causal prior".to_owned());
                }
            }
        }
        let group = self.author(
            StoredWriterKind::Visibility,
            if visible { "01" } else { "00" },
        )?;
        Ok(WriterVisibilityGroup {
            id: group.id,
            operation_id: group.operation_id,
            target_group_id: target_group_id.to_owned(),
            visible,
        })
    }

    pub fn close(&mut self) {
        if self.closed {
            return;
        }
        self.closed = true;
        self.leases.borrow_mut().remove(&self.key);
    }

    fn author(&mut self, kind: StoredWriterKind, body_hex: &str) -> Result<WriterGroup, String> {
        self.require_open()?;
        let group = reserve_from_state(&mut self.state.borrow_mut(), self.key)?;
        let mut state = self.state.borrow_mut();
        if state.groups.contains_key(&group.id) {
            return Err("group identity is already occupied".to_owned());
        }
        let actor_id = group.id.split(':').next().unwrap().to_owned();
        let counter = group
            .id
            .split(':')
            .nth(1)
            .unwrap()
            .parse()
            .expect("reserved counter");
        state.groups.insert(
            group.id.clone(),
            StoredWriterGroup {
                actor_id,
                counter,
                kind,
                body_hex: body_hex.to_owned(),
            },
        );
        Ok(group)
    }

    fn require_open(&self) -> Result<(), String> {
        if self.closed || !self.leases.borrow().contains(&self.key) {
            return Err("writer handle is closed".to_owned());
        }
        require_healthy_state(&self.state.borrow())?;
        Ok(())
    }
}

fn reserve_from_state(state: &mut WriterIdentityState, key: u64) -> Result<WriterGroup, String> {
    let mut writer = decode_writer_record(
        state
            .writers
            .get(&key)
            .expect("writer exists before counter reservation"),
    )?;
    let counter = match writer.next_counter {
        WriterCounterState::Next(counter) => counter,
        WriterCounterState::Exhausted => return Err("actor counter exhausted".to_owned()),
    };
    writer.next_counter = match counter.checked_add(1) {
        Some(next) => WriterCounterState::Next(next),
        None => WriterCounterState::Exhausted,
    };
    state.writers.insert(key, encode_writer_record(&writer));
    let id = format!("{}:{counter}", writer.actor_id);
    Ok(WriterGroup {
        operation_id: format!("{id}:0"),
        id,
    })
}

fn require_healthy_state(state: &WriterIdentityState) -> Result<(), String> {
    let actors: HashSet<_> = state
        .writers
        .values()
        .map(decode_writer_record)
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .map(|record| record.actor_id)
        .collect();
    for envelope in state.outbox.values() {
        if !actors.contains(envelope.group_id.split(':').next().unwrap()) {
            return Err("writer state is corrupt".to_owned());
        }
    }
    Ok(())
}

fn encode_writer_record(record: &DecodedWriterRecord) -> WriterRecordBytes {
    let mut bytes = vec![0_u8; 26];
    bytes[0] = 1;
    let actor = decode_hex(&record.actor_id).expect("validated actor bytes");
    bytes[1..17].copy_from_slice(&actor);
    let counter = match record.next_counter {
        WriterCounterState::Next(counter) => counter,
        WriterCounterState::Exhausted => {
            bytes[17] = 1;
            u64::MAX
        }
    };
    bytes[18..26].copy_from_slice(&counter.to_be_bytes());
    WriterRecordBytes {
        bytes_hex: encode_hex(&bytes),
        byte_length: bytes.len(),
        checksum: format!("{:08x}", crc32(&bytes)),
    }
}

fn decode_writer_record(record: &WriterRecordBytes) -> Result<DecodedWriterRecord, String> {
    let bytes = decode_hex(&record.bytes_hex)?;
    if record.byte_length != 26
        || bytes.len() != record.byte_length
        || record.checksum.len() != 8
        || !record
            .checksum
            .bytes()
            .all(|byte| byte.is_ascii_digit() || (b'a'..=b'f').contains(&byte))
        || record.checksum != format!("{:08x}", crc32(&bytes))
        || bytes[0] != 1
    {
        return Err("writer state is corrupt".to_owned());
    }
    let actor_id = encode_hex(&bytes[1..17]);
    if actor_id == "0".repeat(32) {
        return Err("writer state is corrupt".to_owned());
    }
    let counter = u64::from_be_bytes(bytes[18..26].try_into().unwrap());
    let next_counter = match (bytes[17], counter) {
        (0, counter) => WriterCounterState::Next(counter),
        (1, u64::MAX) => WriterCounterState::Exhausted,
        _ => return Err("writer state is corrupt".to_owned()),
    };
    Ok(DecodedWriterRecord {
        actor_id,
        next_counter,
    })
}

fn decode_hex(value: &str) -> Result<Vec<u8>, String> {
    if value.is_empty() || !value.len().is_multiple_of(2) {
        return Err("writer state is corrupt".to_owned());
    }
    value
        .as_bytes()
        .chunks_exact(2)
        .map(|pair| {
            let text = std::str::from_utf8(pair).map_err(|_| "writer state is corrupt")?;
            u8::from_str_radix(text, 16).map_err(|_| "writer state is corrupt".to_owned())
        })
        .collect()
}

fn encode_hex(bytes: &[u8]) -> String {
    let mut output = String::with_capacity(bytes.len() * 2);
    for byte in bytes {
        write!(&mut output, "{byte:02x}").expect("writing to String cannot fail");
    }
    output
}

fn crc32(bytes: &[u8]) -> u32 {
    let mut checksum = u32::MAX;
    for byte in bytes {
        checksum ^= u32::from(*byte);
        for _ in 0..8 {
            checksum = (checksum >> 1) ^ if checksum & 1 == 1 { 0xedb8_8320 } else { 0 };
        }
    }
    checksum ^ u32::MAX
}

fn canonical_writer_epoch(value: &str) -> Result<u64, String> {
    let epoch = value
        .parse::<u64>()
        .map_err(|_| "writer epoch must be canonical u64".to_owned())?;
    if epoch.to_string() != value {
        return Err("writer epoch must be canonical u64".to_owned());
    }
    Ok(epoch)
}

impl Drop for WriterIdentityHandle {
    fn drop(&mut self) {
        self.close();
    }
}

impl RecoveryCause {
    fn bounded(mut self) -> Self {
        self.message = self.message.chars().take(512).collect();
        self
    }
}
