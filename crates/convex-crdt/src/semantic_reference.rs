use std::collections::{BTreeMap, HashMap, HashSet};

use crate::protocol::{
    CanonicalValue, Container, ContainerKind, DeliveryOutcome, Group, Operation, Scenario,
};
use serde_json::Value;

use crate::{codec_reference, reference};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) enum SemanticErrorCode {
    UnknownDependency,
    ActorChain,
    CrossActorVisibility,
    RootOperationAlias,
    ContainerKindMismatch,
    UnknownReference,
    NoncausalReference,
    CrossContainerReference,
    ReferenceKindMismatch,
    ScalarOutOfRange,
    InvalidTextMarkRange,
    OwnerInvalid,
    OwnerPathMismatch,
    OwnerNotUnique,
    OwnershipCycle,
    TargetNotLive,
    StructuralIdentityNotLive,
    AuthorTreeCycle,
    EmptyGroup,
    MixedVisibilityGroup,
    SelfDependency,
    DependencyCycle,
}

impl SemanticErrorCode {
    pub(crate) const fn code(self) -> &'static str {
        match self {
            Self::UnknownDependency => "unknownDependency",
            Self::ActorChain => "actorChain",
            Self::CrossActorVisibility => "crossActorVisibility",
            Self::RootOperationAlias => "rootOperationAlias",
            Self::ContainerKindMismatch => "containerKindMismatch",
            Self::UnknownReference => "unknownReference",
            Self::NoncausalReference => "noncausalReference",
            Self::CrossContainerReference => "crossContainerReference",
            Self::ReferenceKindMismatch => "referenceKindMismatch",
            Self::ScalarOutOfRange => "scalarOutOfRange",
            Self::InvalidTextMarkRange => "invalidTextMarkRange",
            Self::OwnerInvalid => "ownerInvalid",
            Self::OwnerPathMismatch => "ownerPathMismatch",
            Self::OwnerNotUnique => "ownerNotUnique",
            Self::OwnershipCycle => "ownershipCycle",
            Self::TargetNotLive => "targetNotLive",
            Self::StructuralIdentityNotLive => "structuralIdentityNotLive",
            Self::AuthorTreeCycle => "authorTreeCycle",
            Self::EmptyGroup => "emptyGroup",
            Self::MixedVisibilityGroup => "mixedVisibilityGroup",
            Self::SelfDependency => "selfDependency",
            Self::DependencyCycle => "dependencyCycle",
        }
    }
}

#[derive(Clone, Copy)]
struct Located<'a> {
    group: &'a Group,
    ordinal: usize,
    operation: &'a Operation,
}

fn depends_on(group: &Group, target: &str, groups: &HashMap<&str, &Group>) -> bool {
    let mut pending: Vec<_> = group
        .dependency_group_ids
        .iter()
        .map(String::as_str)
        .collect();
    let mut seen = HashSet::new();
    while let Some(id) = pending.pop() {
        if id == target {
            return true;
        }
        if seen.insert(id) {
            if let Some(dependency) = groups.get(id) {
                pending.extend(dependency.dependency_group_ids.iter().map(String::as_str));
            }
        }
    }
    false
}

fn is_known(source: Located<'_>, target: Located<'_>, groups: &HashMap<&str, &Group>) -> bool {
    source.group.id == target.group.id && target.ordinal < source.ordinal
        || depends_on(source.group, &target.group.id, groups)
}

fn require_reference<'a>(
    source: Located<'a>,
    id: &str,
    operations: &HashMap<&'a str, Located<'a>>,
    groups: &HashMap<&str, &Group>,
) -> Result<Located<'a>, SemanticErrorCode> {
    let target = operations
        .get(id)
        .copied()
        .ok_or(SemanticErrorCode::UnknownReference)?;
    if !is_known(source, target, groups) {
        return Err(SemanticErrorCode::NoncausalReference);
    }
    Ok(target)
}

fn require_same_container(
    source: Located<'_>,
    target: Located<'_>,
) -> Result<(), SemanticErrorCode> {
    if source.operation.container_id() == target.operation.container_id() {
        Ok(())
    } else {
        Err(SemanticErrorCode::CrossContainerReference)
    }
}

fn require_scalar(
    source: Located<'_>,
    id: &str,
    operations: &HashMap<&str, Located<'_>>,
    groups: &HashMap<&str, &Group>,
) -> Result<(), SemanticErrorCode> {
    let (operation, offset) = id
        .rsplit_once('/')
        .ok_or(SemanticErrorCode::ScalarOutOfRange)?;
    let offset: usize = offset
        .parse()
        .map_err(|_| SemanticErrorCode::ScalarOutOfRange)?;
    let insert = require_reference(source, operation, operations, groups)?;
    require_same_container(source, insert)?;
    let Operation::TextInsert { text, .. } = insert.operation else {
        return Err(SemanticErrorCode::ReferenceKindMismatch);
    };
    if offset >= text.chars().count() {
        return Err(SemanticErrorCode::ScalarOutOfRange);
    }
    Ok(())
}

fn operation_value(operation: &Operation) -> Option<&CanonicalValue> {
    match operation {
        Operation::RegisterAssign { value, .. }
        | Operation::SetAdd { value, .. }
        | Operation::MapAssign { value, .. }
        | Operation::SequenceInsert { value, .. }
        | Operation::TextMarkAssign { value, .. }
        | Operation::TreeInsert { value, .. } => Some(value),
        _ => None,
    }
}

fn walk_container_values<'a>(
    value: &'a CanonicalValue,
    output: &mut Vec<(&'a str, ContainerKind)>,
) {
    match value {
        CanonicalValue::Container {
            container_id: id,
            kind,
        } => output.push((id, *kind)),
        CanonicalValue::Array { items } => {
            for item in items {
                walk_container_values(item, output);
            }
        }
        CanonicalValue::Object { entries } => {
            for entry in entries {
                walk_container_values(&entry.value, output);
            }
        }
        _ => {}
    }
}

fn value_at_path<'a>(mut value: &'a CanonicalValue, path: &Value) -> Option<&'a CanonicalValue> {
    for segment in path.as_array()? {
        value = if let Some(key) = segment.get("key").and_then(Value::as_str) {
            let CanonicalValue::Object { entries } = value else {
                return None;
            };
            &entries.iter().find(|entry| entry.key == key)?.value
        } else {
            let index = segment.get("index").and_then(Value::as_str)?;
            let CanonicalValue::Array { items } = value else {
                return None;
            };
            items.get(index.parse::<usize>().ok()?)?
        };
    }
    Some(value)
}

fn validate_ownership(
    groups: &[Group],
    operations: &HashMap<&str, Located<'_>>,
) -> Result<(), SemanticErrorCode> {
    let mut occurrences = HashMap::<&str, usize>::new();
    for located in operations.values() {
        if let Some(value) = operation_value(located.operation) {
            let mut found = Vec::new();
            walk_container_values(value, &mut found);
            for (id, _) in found {
                *occurrences.entry(id).or_default() += 1;
            }
        }
    }
    let mut ownership = HashMap::<&str, &str>::new();
    for group in groups {
        for operation in &group.operations {
            let Operation::ContainerCreate { id, kind, owner } = operation else {
                continue;
            };
            let owner_operation = operations
                .get(owner.operation_id.as_str())
                .copied()
                .ok_or(SemanticErrorCode::OwnerInvalid)?;
            if owner_operation.group.id != group.id {
                return Err(SemanticErrorCode::OwnerInvalid);
            }
            let Some(value) = operation_value(owner_operation.operation) else {
                return Err(SemanticErrorCode::OwnerInvalid);
            };
            let path = serde_json::to_value(&owner.path).ok();
            match path.as_ref().and_then(|path| value_at_path(value, path)) {
                Some(CanonicalValue::Container {
                    container_id: found,
                    kind: found_kind,
                }) if found == id && found_kind == kind => {}
                _ => return Err(SemanticErrorCode::OwnerPathMismatch),
            }
            if occurrences.get(id.as_str()) != Some(&1) {
                return Err(SemanticErrorCode::OwnerNotUnique);
            }
            ownership.insert(
                id,
                owner_operation
                    .operation
                    .container_id()
                    .ok_or(SemanticErrorCode::OwnerInvalid)?,
            );
        }
    }
    for child in ownership.keys() {
        let mut cursor = Some(*child);
        let mut seen = HashSet::new();
        while let Some(id) = cursor {
            if !seen.insert(id) {
                return Err(SemanticErrorCode::OwnershipCycle);
            }
            cursor = ownership.get(id).copied();
        }
    }
    Ok(())
}

fn causal_groups<'a>(group: &Group, groups: &'a [Group]) -> Vec<&'a Group> {
    let by_id: HashMap<_, _> = groups.iter().map(|item| (item.id.as_str(), item)).collect();
    groups
        .iter()
        .filter(|candidate| depends_on(group, &candidate.id, &by_id))
        .collect()
}

fn author_observation(group: &Group, containers: &[Container], groups: &[Group]) -> Value {
    let causal = causal_groups(group, groups);
    let delivery = causal
        .iter()
        .map(|item| item.id.clone())
        .collect::<Vec<_>>();
    let scenario = Scenario {
        format: "convex-crdt-scenario/v1".to_owned(),
        law: "semantic.invalid".to_owned(),
        name: "author view".to_owned(),
        epoch: group.epoch.clone(),
        containers: containers.to_vec(),
        groups: causal.into_iter().cloned().collect(),
        deliveries: Vec::new(),
        prefixes: Vec::new(),
        expected: Value::Null,
    };
    reference::evaluate(&scenario, &delivery)
}

fn author_observation_at(source: Located<'_>, containers: &[Container], groups: &[Group]) -> Value {
    let causal = causal_groups(source.group, groups);
    let mut delivery = causal
        .iter()
        .map(|item| item.id.clone())
        .collect::<Vec<_>>();
    let mut authored = causal.into_iter().cloned().collect::<Vec<_>>();
    if source.ordinal > 0 {
        let mut prefix = source.group.clone();
        prefix.operations.truncate(source.ordinal);
        delivery.push(prefix.id.clone());
        authored.push(prefix);
    }
    let scenario = Scenario {
        format: "convex-crdt-scenario/v1".to_owned(),
        law: "semantic.invalid".to_owned(),
        name: "author view at operation".to_owned(),
        epoch: source.group.epoch.clone(),
        containers: containers.to_vec(),
        groups: authored,
        deliveries: Vec::new(),
        prefixes: Vec::new(),
        expected: Value::Null,
    };
    reference::evaluate(&scenario, &delivery)
}

fn require_contiguous_text_mark_range(
    source: Located<'_>,
    containers: &[Container],
    groups: &[Group],
    scalar_ids: &[String],
) -> Result<(), SemanticErrorCode> {
    let observation = author_observation_at(source, containers, groups);
    let container_id = source
        .operation
        .container_id()
        .ok_or(SemanticErrorCode::InvalidTextMarkRange)?;
    let visible = observation
        .get(container_id)
        .and_then(|value| value.get("scalars"))
        .and_then(Value::as_array)
        .ok_or(SemanticErrorCode::InvalidTextMarkRange)?;
    let first = visible
        .iter()
        .position(|value| value.as_str() == scalar_ids.first().map(String::as_str))
        .ok_or(SemanticErrorCode::InvalidTextMarkRange)?;
    if visible
        .get(first..first + scalar_ids.len())
        .is_none_or(|range| {
            range
                .iter()
                .map(Value::as_str)
                .ne(scalar_ids.iter().map(|value| Some(value.as_str())))
        })
    {
        return Err(SemanticErrorCode::InvalidTextMarkRange);
    }
    Ok(())
}

fn structural_identity_is_live(observation: &Value, container_id: &str, id: &str) -> bool {
    let Some(value) = observation.get(container_id) else {
        return false;
    };
    match value.get("kind").and_then(Value::as_str) {
        Some("sequence") => value
            .get("elements")
            .and_then(Value::as_array)
            .is_some_and(|items| {
                items
                    .iter()
                    .any(|item| item.get("id") == Some(&Value::String(id.to_owned())))
            }),
        Some("tree") => tree_contains(value.get("roots"), id),
        _ => false,
    }
}

fn tree_contains(nodes: Option<&Value>, id: &str) -> bool {
    nodes.and_then(Value::as_array).is_some_and(|nodes| {
        nodes.iter().any(|node_id| {
            node_id.get("id").and_then(Value::as_str) == Some(id)
                || tree_contains(node_id.get("children"), id)
        })
    })
}

fn validate_actor_chain(groups: &[Group]) -> Result<(), SemanticErrorCode> {
    let by_id: HashMap<_, _> = groups
        .iter()
        .map(|group| (group.id.as_str(), group))
        .collect();
    let mut actors = HashMap::<(&str, &str), Vec<&Group>>::new();
    for group in groups {
        actors
            .entry((&group.epoch, &group.actor_id))
            .or_default()
            .push(group);
    }
    for authored in actors.values_mut() {
        authored.sort_by(|left, right| {
            left.counter
                .len()
                .cmp(&right.counter.len())
                .then_with(|| left.counter.cmp(&right.counter))
        });
        for pair in authored.windows(2) {
            if !depends_on(pair[1], &pair[0].id, &by_id) {
                return Err(SemanticErrorCode::ActorChain);
            }
        }
    }
    Ok(())
}

fn validate_group_structure(groups: &[Group]) -> Result<(), SemanticErrorCode> {
    let by_id: HashMap<_, _> = groups
        .iter()
        .map(|group| (group.id.as_str(), group))
        .collect();
    for group in groups {
        if group.operations.is_empty() {
            return Err(SemanticErrorCode::EmptyGroup);
        }
        let visibility = group
            .operations
            .iter()
            .filter(|operation| matches!(operation, Operation::GroupVisibilityAssign { .. }))
            .count();
        if visibility > 0 && (visibility != 1 || group.operations.len() != 1) {
            return Err(SemanticErrorCode::MixedVisibilityGroup);
        }
        if group
            .dependency_group_ids
            .iter()
            .any(|dependency| dependency == &group.id)
        {
            return Err(SemanticErrorCode::SelfDependency);
        }
    }
    let mut finished = HashSet::new();
    for start in by_id.keys().copied() {
        if finished.contains(start) {
            continue;
        }
        let mut active = HashSet::new();
        let mut stack = vec![(start, false)];
        while let Some((id, expanded)) = stack.pop() {
            if expanded {
                active.remove(id);
                finished.insert(id);
                continue;
            }
            if finished.contains(id) {
                continue;
            }
            if !active.insert(id) {
                return Err(SemanticErrorCode::DependencyCycle);
            }
            stack.push((id, true));
            if let Some(group) = by_id.get(id) {
                stack.extend(
                    group
                        .dependency_group_ids
                        .iter()
                        .filter(|dependency| by_id.contains_key(dependency.as_str()))
                        .map(|dependency| (dependency.as_str(), false)),
                );
            }
        }
    }
    Ok(())
}

// Keeping the operation algebra in one exhaustive match makes omissions visible in review.
#[expect(clippy::too_many_lines)]
fn validate_references(
    containers: &[Container],
    groups: &[Group],
    operations: &HashMap<&str, Located<'_>>,
) -> Result<(), SemanticErrorCode> {
    let by_id: HashMap<_, _> = groups
        .iter()
        .map(|group| (group.id.as_str(), group))
        .collect();
    let roots: HashSet<_> = containers
        .iter()
        .map(|container_id| container_id.id.as_str())
        .collect();
    for source in operations.values().copied() {
        if let Some(container_id) = source.operation.container_id() {
            if !roots.contains(container_id) {
                let creator = require_reference(source, container_id, operations, &by_id)?;
                if !matches!(creator.operation, Operation::ContainerCreate { .. }) {
                    return Err(SemanticErrorCode::ReferenceKindMismatch);
                }
            }
        }
        if let Some(value) = operation_value(source.operation) {
            let mut references = Vec::new();
            walk_container_values(value, &mut references);
            for (id, _) in references {
                if !roots.contains(id) {
                    let creator = require_reference(source, id, operations, &by_id)?;
                    if !matches!(creator.operation, Operation::ContainerCreate { .. }) {
                        return Err(SemanticErrorCode::ReferenceKindMismatch);
                    }
                }
            }
        }
        match source.operation {
            Operation::SequenceInsert {
                after_position_id: Some(anchor),
                ..
            }
            | Operation::SequenceMove {
                after_position_id: Some(anchor),
                ..
            } => {
                let target = require_reference(source, anchor, operations, &by_id)?;
                require_same_container(source, target)?;
                if !matches!(
                    target.operation,
                    Operation::SequenceInsert { .. } | Operation::SequenceMove { .. }
                ) {
                    return Err(SemanticErrorCode::ReferenceKindMismatch);
                }
            }
            Operation::SequenceMove {
                container_id,
                element_id,
                ..
            }
            | Operation::SequenceRetract {
                container_id,
                element_id,
                ..
            } => {
                let target = require_reference(source, element_id, operations, &by_id)?;
                require_same_container(source, target)?;
                if !matches!(target.operation, Operation::SequenceInsert { .. }) {
                    return Err(SemanticErrorCode::ReferenceKindMismatch);
                }
                let created_earlier_in_group =
                    target.group.id == source.group.id && target.ordinal < source.ordinal;
                let observation = author_observation(source.group, containers, groups);
                if !created_earlier_in_group
                    && !structural_identity_is_live(&observation, container_id, element_id)
                {
                    return Err(SemanticErrorCode::StructuralIdentityNotLive);
                }
            }
            Operation::TextInsert {
                after_scalar_id: Some(anchor),
                ..
            } => require_scalar(source, anchor, operations, &by_id)?,
            Operation::TextRetract {
                scalar_ids: items, ..
            } => {
                for item in items {
                    require_scalar(source, item, operations, &by_id)?;
                }
            }
            Operation::TextMarkAssign {
                scalar_ids: items, ..
            }
            | Operation::TextMarkRetract {
                scalar_ids: items, ..
            } => {
                for item in items {
                    require_scalar(source, item, operations, &by_id)?;
                }
                require_contiguous_text_mark_range(source, containers, groups, items)?;
            }
            Operation::TreeInsert {
                parent_node_id,
                after_position_id,
                ..
            }
            | Operation::TreeMove {
                parent_node_id,
                after_position_id,
                ..
            } => {
                if let Some(parent_node_id) = parent_node_id {
                    let target = require_reference(source, parent_node_id, operations, &by_id)?;
                    require_same_container(source, target)?;
                    if !matches!(target.operation, Operation::TreeInsert { .. }) {
                        return Err(SemanticErrorCode::ReferenceKindMismatch);
                    }
                }
                if let Some(anchor) = after_position_id {
                    let target = require_reference(source, anchor, operations, &by_id)?;
                    require_same_container(source, target)?;
                    let anchor_parent = match target.operation {
                        Operation::TreeInsert { parent_node_id, .. }
                        | Operation::TreeMove { parent_node_id, .. } => parent_node_id.as_deref(),
                        _ => return Err(SemanticErrorCode::ReferenceKindMismatch),
                    };
                    // An anchor orders a placement among one parent's children, so an anchor under
                    // a different parent names a position that does not exist in this sibling list.
                    if anchor_parent != parent_node_id.as_deref() {
                        return Err(SemanticErrorCode::CrossContainerReference);
                    }
                }
                if let Operation::TreeMove {
                    container_id,
                    node_id,
                    ..
                } = source.operation
                {
                    let target = require_reference(source, node_id, operations, &by_id)?;
                    require_same_container(source, target)?;
                    if !matches!(target.operation, Operation::TreeInsert { .. }) {
                        return Err(SemanticErrorCode::ReferenceKindMismatch);
                    }
                    let created_earlier_in_group =
                        target.group.id == source.group.id && target.ordinal < source.ordinal;
                    let observation = author_observation(source.group, containers, groups);
                    if !created_earlier_in_group
                        && !structural_identity_is_live(&observation, container_id, node_id)
                    {
                        return Err(SemanticErrorCode::StructuralIdentityNotLive);
                    }
                }
            }
            Operation::TreeRetract {
                container_id,
                node_id,
                ..
            } => {
                let target = require_reference(source, node_id, operations, &by_id)?;
                require_same_container(source, target)?;
                if !matches!(target.operation, Operation::TreeInsert { .. }) {
                    return Err(SemanticErrorCode::ReferenceKindMismatch);
                }
                let created_earlier_in_group =
                    target.group.id == source.group.id && target.ordinal < source.ordinal;
                let observation = author_observation(source.group, containers, groups);
                if !created_earlier_in_group
                    && !structural_identity_is_live(&observation, container_id, node_id)
                {
                    return Err(SemanticErrorCode::StructuralIdentityNotLive);
                }
            }
            _ => {}
        }
    }
    Ok(())
}

fn validate_author_tree_cycles(
    containers: &[Container],
    groups: &[Group],
) -> Result<(), SemanticErrorCode> {
    for group in groups {
        let observation = author_observation(group, containers, groups);
        let mut parents = HashMap::<String, Option<String>>::new();
        for container_id in containers {
            if container_id.kind == ContainerKind::Tree {
                collect_tree_parents(observation.get(&container_id.id), None, &mut parents);
            }
        }
        for operation in &group.operations {
            match operation {
                Operation::TreeInsert {
                    node_id,
                    parent_node_id,
                    ..
                }
                | Operation::TreeMove {
                    node_id,
                    parent_node_id,
                    ..
                } => {
                    parents.insert(node_id.clone(), parent_node_id.clone());
                }
                _ => {}
            }
        }
        for node_id in parents.keys() {
            let mut cursor = Some(node_id.as_str());
            let mut seen = HashSet::new();
            while let Some(current) = cursor {
                if !seen.insert(current) {
                    return Err(SemanticErrorCode::AuthorTreeCycle);
                }
                cursor = parents.get(current).and_then(Option::as_deref);
            }
        }
    }
    Ok(())
}

fn collect_tree_parents(
    value: Option<&Value>,
    parent_node_id: Option<&str>,
    output: &mut HashMap<String, Option<String>>,
) {
    let nodes = value
        .and_then(|value| value.get("roots").or(Some(value)))
        .and_then(Value::as_array);
    let Some(nodes) = nodes else { return };
    for node_id in nodes {
        let Some(id) = node_id.get("id").and_then(Value::as_str) else {
            continue;
        };
        output.insert(id.to_owned(), parent_node_id.map(str::to_owned));
        collect_tree_parents(node_id.get("children"), Some(id), output);
    }
}

pub(crate) fn validate(
    epoch: &str,
    containers: &[Container],
    groups: &[Group],
) -> Result<(), SemanticErrorCode> {
    validate_group_structure(groups)?;
    validate_actor_chain(groups)?;
    let operations: HashMap<_, _> = groups
        .iter()
        .flat_map(|group| {
            group
                .operations
                .iter()
                .enumerate()
                .map(move |(ordinal, operation)| {
                    (
                        operation.id(),
                        Located {
                            group,
                            ordinal,
                            operation,
                        },
                    )
                })
        })
        .collect();
    validate_ownership(groups, &operations)?;
    validate_references(containers, groups, &operations)?;
    validate_author_tree_cycles(containers, groups)?;
    let scenario = Scenario {
        format: "convex-crdt-scenario/v1".to_owned(),
        law: "semantic.invalid".to_owned(),
        name: "semantic validation".to_owned(),
        epoch: epoch.to_owned(),
        containers: containers.to_vec(),
        groups: groups.to_vec(),
        deliveries: Vec::new(),
        prefixes: Vec::new(),
        expected: Value::Null,
    };
    scenario.validate().map_err(|error| {
        let message = error.to_string();
        classify(&message)
            .unwrap_or_else(|| panic!("unclassified semantic protocol invariant: {message}"))
    })
}

fn classify(message: &str) -> Option<SemanticErrorCode> {
    if message.contains("invalid dependency") || message.contains("unknown dependency") {
        Some(SemanticErrorCode::UnknownDependency)
    } else if message.contains("crosses actor sessions") {
        Some(SemanticErrorCode::CrossActorVisibility)
    } else if message.contains("aliases an operation id") {
        Some(SemanticErrorCode::RootOperationAlias)
    } else if message.contains("wrong container kind") {
        Some(SemanticErrorCode::ContainerKindMismatch)
    } else if message.contains("noncausal") || message.contains("does not causally precede") {
        Some(SemanticErrorCode::NoncausalReference)
    } else if message.contains("not live in its author view")
        || message.contains("without a live ownership root")
    {
        Some(SemanticErrorCode::TargetNotLive)
    } else if message.contains("targets another visibility group") {
        Some(SemanticErrorCode::ReferenceKindMismatch)
    } else if message.contains("unknown groupId")
        || message.contains("unknown target")
        // A root container is not an owned dynamic container, so publishing it as a value names
        // no valid owned reference. TypeScript settles this as unknownReference through its own
        // ownership pass; the code travels with the value-position disagreement this family
        // already carries, and the two must at least agree on one answer rather than one of them
        // reaching an unclassified panic.
        || message.contains("cannot be published as an owned reference")
    {
        Some(SemanticErrorCode::UnknownReference)
    } else if message.contains("ownership cycle") {
        Some(SemanticErrorCode::OwnershipCycle)
    } else {
        None
    }
}

#[derive(Clone)]
pub(crate) struct SemanticSubject {
    epoch: String,
    containers: Vec<Container>,
    applied: BTreeMap<String, Group>,
    settlements: BTreeMap<String, Vec<u8>>,
}

#[derive(Debug, Eq, PartialEq)]
pub(crate) enum DeliveryError {
    Codec(codec_reference::CodecError),
    Semantic(SemanticErrorCode),
}

impl SemanticSubject {
    pub(crate) fn new(epoch: String, containers: Vec<Container>) -> Self {
        Self {
            epoch,
            containers,
            applied: BTreeMap::new(),
            settlements: BTreeMap::new(),
        }
    }

    pub(crate) fn reopen(&self) -> Self {
        self.clone()
    }

    pub(crate) fn deliver(&mut self, bytes: &[u8]) -> Result<DeliveryOutcome, DeliveryError> {
        self.deliver_batch(&[bytes])
    }

    pub(crate) fn deliver_batch(
        &mut self,
        batch: &[&[u8]],
    ) -> Result<DeliveryOutcome, DeliveryError> {
        let groups = batch
            .iter()
            .map(|bytes| codec_reference::decode_group(bytes).map_err(DeliveryError::Codec))
            .collect::<Result<Vec<_>, _>>()?;
        let mut candidate: Vec<_> = self.applied.values().cloned().collect();
        candidate.extend(groups.iter().cloned());
        validate(&self.epoch, &self.containers, &candidate).map_err(DeliveryError::Semantic)?;
        for (group, bytes) in groups.into_iter().zip(batch) {
            self.applied.insert(group.id.clone(), group.clone());
            self.settlements.insert(group.id, bytes.to_vec());
        }
        Ok(DeliveryOutcome::Applied {
            activated: Vec::new(),
        })
    }

    pub(crate) fn durable_counts(&self) -> (usize, usize) {
        (self.applied.len(), self.settlements.len())
    }

    pub(crate) fn observe(&self) -> Value {
        let groups: Vec<_> = self.applied.values().cloned().collect();
        let delivery: Vec<_> = self.applied.keys().cloned().collect();
        reference::evaluate(
            &Scenario {
                format: "convex-crdt-scenario/v1".to_owned(),
                law: "semantic.invalid".to_owned(),
                name: "semantic subject".to_owned(),
                epoch: self.epoch.clone(),
                containers: self.containers.clone(),
                groups,
                deliveries: Vec::new(),
                prefixes: Vec::new(),
                expected: Value::Null,
            },
            &delivery,
        )
    }
}
