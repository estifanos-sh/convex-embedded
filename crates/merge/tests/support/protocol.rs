#![allow(dead_code, unused_imports)]

use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::{
    cmp::Ordering,
    collections::{HashMap, HashSet},
    fmt,
};

pub(crate) use merge::protocol::*;

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct FixtureError(String);

impl FixtureError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for FixtureError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for FixtureError {}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Manifest {
    pub laws: Vec<String>,
    pub cases: Vec<ManifestFile>,
    pub binding: Vec<ManifestFile>,
    pub transitions: Vec<ManifestFile>,
    pub identity: Vec<ManifestFile>,
    pub maintenance: Vec<ManifestFile>,
    pub capsule: Vec<ManifestFile>,
    pub checkpoint: Vec<ManifestFile>,
    pub limits: Vec<ManifestFile>,
    pub hosted: Vec<ManifestFile>,
    pub codec: Vec<ManifestFile>,
    #[serde(rename = "productionCodec")]
    pub production_codec: Vec<ManifestFile>,
    pub observation: Vec<ManifestFile>,
    pub projection: Vec<ManifestFile>,
    pub invalid: Vec<ManifestFile>,
}

#[derive(Clone, Debug, Eq, Hash, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ManifestFile {
    pub path: String,
}

impl Manifest {
    pub(crate) fn decode_json(bytes: &[u8]) -> Result<Self, FixtureError> {
        let manifest: Self = serde_json::from_slice(bytes)
            .map_err(|error| FixtureError::new(format!("invalid manifest JSON: {error}")))?;
        require_unique(&manifest.laws, "manifest laws")?;
        if manifest.laws.iter().any(String::is_empty) {
            return Err(FixtureError::new("manifest entries must not be empty"));
        }
        validate_manifest_files(&manifest.cases, "cases")?;
        validate_manifest_files(&manifest.binding, "binding")?;
        validate_manifest_files(&manifest.transitions, "transitions")?;
        validate_manifest_files(&manifest.identity, "identity")?;
        validate_manifest_files(&manifest.maintenance, "maintenance")?;
        validate_manifest_files(&manifest.capsule, "maintenance")?;
        validate_manifest_files(&manifest.checkpoint, "maintenance")?;
        validate_manifest_files(&manifest.limits, "")?;
        validate_manifest_files(&manifest.hosted, "hosted")?;
        validate_manifest_files(&manifest.codec, "codec")?;
        validate_manifest_files(&manifest.production_codec, "production-codec")?;
        validate_manifest_files(&manifest.observation, "observation")?;
        validate_manifest_files(&manifest.projection, "projection")?;
        validate_manifest_files(&manifest.invalid, "invalid")?;
        Ok(manifest)
    }
}

fn validate_manifest_files(files: &[ManifestFile], directory: &str) -> Result<(), FixtureError> {
    let mut previous = None;
    let mut paths = HashSet::new();
    for file in files {
        // An empty directory names the corpus root, where a file carries no path separator.
        let in_directory = if directory.is_empty() {
            !file.path.contains('/')
        } else {
            file.path.starts_with(&format!("{directory}/"))
        };
        if !in_directory
            || std::path::Path::new(&file.path).extension() != Some(std::ffi::OsStr::new("json"))
            || file.path.contains("..")
            || file.path.contains('\\')
        {
            return Err(FixtureError::new(format!(
                "manifest path {} is not confined to {directory}/",
                file.path
            )));
        }
        if !paths.insert(file.path.as_str()) {
            return Err(FixtureError::new(format!(
                "manifest {directory} paths must be unique"
            )));
        }
        if previous.is_some_and(|path: &str| path.as_bytes() >= file.path.as_bytes()) {
            return Err(FixtureError::new(format!(
                "manifest {directory} paths must be sorted by UTF-8 bytes"
            )));
        }
        previous = Some(file.path.as_str());
    }
    Ok(())
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct Scenario {
    pub law: String,
    pub name: String,
    pub epoch: String,
    pub containers: Vec<Container>,
    pub groups: Vec<Group>,
    pub deliveries: Vec<Vec<String>>,
    #[serde(default)]
    pub prefixes: Vec<PrefixAssertion>,
    pub expected: Value,
}

impl Scenario {
    pub(crate) fn decode_json(bytes: &[u8]) -> Result<Self, FixtureError> {
        let scenario: Self = serde_json::from_slice(bytes)
            .map_err(|error| FixtureError::new(format!("invalid scenario JSON: {error}")))?;
        scenario.validate()?;
        Ok(scenario)
    }

    pub(crate) fn validate(&self) -> Result<(), FixtureError> {
        if self.law.is_empty() || self.name.is_empty() || !is_unsigned_decimal(&self.epoch) {
            return Err(FixtureError::new("scenario metadata is not canonical"));
        }
        if self.containers.len() != 1 {
            return Err(FixtureError::new(
                "scenario containers must contain exactly one root",
            ));
        }
        let root_containers: HashMap<_, _> = self
            .containers
            .iter()
            .map(|container_id| (container_id.id.as_str(), container_id.kind))
            .collect();
        let mut containers: HashMap<_, _> = self
            .containers
            .iter()
            .map(|container_id| (container_id.id.as_str(), container_id.kind))
            .collect();
        if containers.len() != self.containers.len() || containers.contains_key("") {
            return Err(FixtureError::new(
                "container ids must be nonempty and unique",
            ));
        }
        for operation in self.groups.iter().flat_map(|group| &group.operations) {
            if let Operation::ContainerCreate { id, kind, .. } = operation {
                if containers.insert(id, *kind).is_some() {
                    return Err(FixtureError::new(format!(
                        "dynamic container {id} collides with another container"
                    )));
                }
            }
        }
        let groups: HashMap<_, _> = self
            .groups
            .iter()
            .map(|group| (group.id.as_str(), group))
            .collect();
        if groups.len() != self.groups.len() {
            return Err(FixtureError::new("group ids must be unique"));
        }
        validate_groups(&self.groups, &containers, &root_containers, &groups)?;
        let ownership = validate_container_ownership(&self.groups, &root_containers)?;
        validate_controls(&self.groups, &groups)?;
        validate_composition_references(&self.groups, &groups, &root_containers, &ownership)?;
        for delivery in self
            .deliveries
            .iter()
            .chain(self.prefixes.iter().map(|prefix| &prefix.delivery))
        {
            if delivery.iter().any(|id| !groups.contains_key(id.as_str())) {
                return Err(FixtureError::new("delivery names an unknown group"));
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct PrefixAssertion {
    pub delivery: Vec<String>,
    pub expected: Value,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TransitionScenario {
    pub laws: Vec<String>,
    pub name: String,
    pub epoch: String,
    pub containers: Vec<Container>,
    pub attempts: Vec<TransitionAttempt>,
    pub steps: Vec<TransitionStep>,
}

impl TransitionScenario {
    pub(crate) fn decode_json(bytes: &[u8]) -> Result<Self, FixtureError> {
        let transition: Self = serde_json::from_slice(bytes)
            .map_err(|error| FixtureError::new(format!("invalid transition JSON: {error}")))?;
        transition.validate()?;
        Ok(transition)
    }

    fn validate(&self) -> Result<(), FixtureError> {
        if self.name.is_empty() || self.laws.is_empty() || !is_unsigned_decimal(&self.epoch) {
            return Err(FixtureError::new("transition metadata is not canonical"));
        }
        require_unique(&self.laws, "transition laws")?;
        if self.containers.len() != 1 {
            return Err(FixtureError::new(
                "transition containers must contain exactly one root",
            ));
        }
        let attempt_ids: Vec<_> = self
            .attempts
            .iter()
            .map(|attempt| attempt.id.clone())
            .collect();
        require_unique(&attempt_ids, "transition attempt ids")?;
        if attempt_ids.iter().any(String::is_empty) {
            return Err(FixtureError::new(
                "transition attempt ids must not be empty",
            ));
        }
        let mut base_groups = HashMap::<String, Group>::new();
        for attempt in &self.attempts {
            base_groups
                .entry(attempt.group.id.clone())
                .or_insert_with(|| attempt.group.clone());
        }
        for attempt in &self.attempts {
            let mut candidate_groups = base_groups.clone();
            candidate_groups.insert(attempt.group.id.clone(), attempt.group.clone());
            Scenario {
                law: self.laws[0].clone(),
                name: self.name.clone(),
                epoch: self.epoch.clone(),
                containers: self.containers.clone(),
                groups: candidate_groups.into_values().collect(),
                deliveries: Vec::new(),
                prefixes: Vec::new(),
                expected: Value::Object(serde_json::Map::new()),
            }
            .validate()?;
        }
        let attempts: HashSet<_> = self
            .attempts
            .iter()
            .map(|attempt| attempt.id.as_str())
            .collect();
        for step in &self.steps {
            if let TransitionStep::Deliver { attempt, .. } = step {
                if !attempts.contains(attempt.as_str()) {
                    return Err(FixtureError::new(format!(
                        "transition step names unknown attempt {attempt}"
                    )));
                }
            }
        }
        Ok(())
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct TransitionAttempt {
    pub id: String,
    pub group: Group,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum TransitionStep {
    Deliver {
        attempt: String,
        expected: DeliveryOutcome,
    },
    Observe {
        expected: Value,
    },
    Reopen,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum DeliveryOutcome {
    Applied {
        activated: Vec<String>,
    },
    Pending,
    Duplicate {
        settlement: SettlementKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<RejectionCode>,
    },
    Rejected {
        code: RejectionCode,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum SettlementKind {
    Applied,
    Rejected,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum RejectionCode {
    IdentityConflict,
    LimitExceeded,
    StaleEpoch,
}

fn is_unsigned_decimal(value: &str) -> bool {
    value == "0"
        || value
            .strip_prefix(|character: char| ('1'..='9').contains(&character))
            .is_some_and(|rest| rest.bytes().all(|byte| byte.is_ascii_digit()))
}

fn is_decimal(value: &str) -> bool {
    is_unsigned_decimal(value)
        || value
            .strip_prefix('-')
            .is_some_and(|rest| is_unsigned_decimal(rest) && rest != "0")
}

fn container_and_kind(operation: &Operation) -> Option<(&str, ContainerKind)> {
    match operation {
        Operation::RegisterAssign { container_id, .. } => {
            Some((container_id, ContainerKind::Register))
        }
        Operation::CountAdd { container_id, .. } => Some((container_id, ContainerKind::Count)),
        Operation::SetAdd { container_id, .. } | Operation::SetRetract { container_id, .. } => {
            Some((container_id, ContainerKind::Set))
        }
        Operation::MapAssign { container_id, .. } | Operation::MapRetract { container_id, .. } => {
            Some((container_id, ContainerKind::Map))
        }
        Operation::SequenceInsert { container_id, .. }
        | Operation::SequenceMove { container_id, .. }
        | Operation::SequenceRetract { container_id, .. } => {
            Some((container_id, ContainerKind::Sequence))
        }
        Operation::TextInsert { container_id, .. }
        | Operation::TextRetract { container_id, .. }
        | Operation::TextMarkAssign { container_id, .. }
        | Operation::TextMarkRetract { container_id, .. } => {
            Some((container_id, ContainerKind::Text))
        }
        Operation::TreeInsert { container_id, .. }
        | Operation::TreeMove { container_id, .. }
        | Operation::TreeRetract { container_id, .. } => Some((container_id, ContainerKind::Tree)),
        Operation::ContainerCreate { .. } | Operation::GroupVisibilityAssign { .. } => None,
    }
}

fn validate_values(operation: &Operation) -> Result<(), FixtureError> {
    let value_result = match operation {
        Operation::RegisterAssign { value, .. }
        | Operation::SetAdd { value, .. }
        | Operation::SetRetract { value, .. }
        | Operation::MapAssign { value, .. }
        | Operation::SequenceInsert { value, .. }
        | Operation::TextMarkAssign { value, .. }
        | Operation::TreeInsert { value, .. } => value.validate(),
        _ => Ok(()),
    };
    value_result.map_err(|error| FixtureError::new(error.to_string()))?;
    match operation {
        Operation::CountAdd { delta, .. } if !is_decimal(delta) => {
            Err(FixtureError::new("count delta is not canonical"))
        }
        Operation::TextInsert { text, .. } if text.is_empty() => {
            Err(FixtureError::new("text insertion must not be empty"))
        }
        Operation::TextRetract { scalar_ids, .. } => require_unique(scalar_ids, "text scalar ids"),
        Operation::TextMarkAssign {
            scalar_ids,
            affinity,
            ..
        }
        | Operation::TextMarkRetract {
            scalar_ids,
            affinity,
            ..
        } => {
            if scalar_ids.is_empty() {
                return Err(FixtureError::new("text mark scalar ids must be nonempty"));
            }
            if affinity.is_none() {
                return Err(FixtureError::new("text mark affinity is required"));
            }
            require_unique(scalar_ids, "text mark scalar ids")
        }
        _ => Ok(()),
    }
}

fn require_unique(values: &[String], subject: &str) -> Result<(), FixtureError> {
    let unique: HashSet<_> = values.iter().collect();
    if unique.len() == values.len() {
        Ok(())
    } else {
        Err(FixtureError::new(format!("{subject} must be unique")))
    }
}

fn validate_groups<'a>(
    all_groups: &'a [Group],
    containers: &HashMap<&str, ContainerKind>,
    root_containers: &HashMap<&str, ContainerKind>,
    groups: &HashMap<&'a str, &'a Group>,
) -> Result<(), FixtureError> {
    let mut operation_ids = HashSet::new();
    for group in all_groups {
        if group.actor_id.is_empty()
            || group.actor_id.contains(':')
            || !is_unsigned_decimal(&group.counter)
            || !is_unsigned_decimal(&group.epoch)
        {
            return Err(FixtureError::new(format!(
                "group {} has a noncanonical identity or epoch",
                group.id
            )));
        }
        if group.id != format!("{}:{}", group.actor_id, group.counter) {
            return Err(FixtureError::new(format!(
                "group {} does not match its actor and counter",
                group.id
            )));
        }
        require_unique(&group.dependency_group_ids, "group dependency_group_ids")?;
        let controls = group
            .operations
            .iter()
            .filter(|operation| matches!(operation, Operation::GroupVisibilityAssign { .. }))
            .count();
        if controls > 0 && (controls != 1 || group.operations.len() != 1) {
            return Err(FixtureError::new(format!(
                "group {} mixes visibility and authored operations",
                group.id
            )));
        }
        for (ordinal, operation) in group.operations.iter().enumerate() {
            if root_containers.contains_key(operation.id()) {
                return Err(FixtureError::new(format!(
                    "root container {} aliases an operation id",
                    operation.id()
                )));
            }
            validate_operation(group, operation, ordinal, containers, &mut operation_ids)?;
        }
        for dependency in &group.dependency_group_ids {
            if dependency == &group.id || !groups.contains_key(dependency.as_str()) {
                return Err(FixtureError::new(format!(
                    "group {} has invalid dependency {dependency}",
                    group.id
                )));
            }
        }
    }
    Ok(())
}

type ValuePath = Vec<(bool, String)>;
type ContainerOccurrence<'a> = (&'a Group, &'a Operation, ValuePath, &'a str, ContainerKind);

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

fn owned_value(operation: &Operation) -> Option<&CanonicalValue> {
    match operation {
        Operation::RegisterAssign { value, .. }
        | Operation::SetAdd { value, .. }
        | Operation::MapAssign { value, .. }
        | Operation::SequenceInsert { value, .. }
        | Operation::TreeInsert { value, .. } => Some(value),
        _ => None,
    }
}

fn collect_container_occurrences<'a>(
    group: &'a Group,
    operation: &'a Operation,
    value: &'a CanonicalValue,
    path: &mut ValuePath,
    output: &mut Vec<ContainerOccurrence<'a>>,
) {
    match value {
        CanonicalValue::Container {
            container_id: id,
            kind,
        } => {
            output.push((group, operation, path.clone(), id, *kind));
        }
        CanonicalValue::Array { items } => {
            for (index, item) in items.iter().enumerate() {
                path.push((false, index.to_string()));
                collect_container_occurrences(group, operation, item, path, output);
                path.pop();
            }
        }
        CanonicalValue::Object { entries } => {
            for entry in entries {
                path.push((true, entry.key.clone()));
                collect_container_occurrences(group, operation, &entry.value, path, output);
                path.pop();
            }
        }
        CanonicalValue::Null
        | CanonicalValue::Boolean { .. }
        | CanonicalValue::String { .. }
        | CanonicalValue::Integer { .. }
        | CanonicalValue::Float { .. }
        | CanonicalValue::Bytes { .. } => {}
    }
}

fn canonical_owner_path(path: &[ValuePathSegment]) -> Result<ValuePath, FixtureError> {
    path.iter()
        .map(|segment| match segment {
            ValuePathSegment::Key(value) => Ok((true, value.key.clone())),
            ValuePathSegment::Index(value) if is_unsigned_decimal(&value.index) => {
                Ok((false, value.index.clone()))
            }
            ValuePathSegment::Index(_) => {
                Err(FixtureError::new("container owner index is not canonical"))
            }
        })
        .collect()
}

fn validate_container_ownership<'a>(
    groups: &'a [Group],
    root_containers: &HashMap<&str, ContainerKind>,
) -> Result<HashMap<&'a str, &'a str>, FixtureError> {
    let operations: HashMap<_, _> = groups
        .iter()
        .flat_map(|group| {
            group
                .operations
                .iter()
                .map(move |operation| (operation.id(), (group, operation)))
        })
        .collect();
    let mut occurrences = Vec::new();
    for group in groups {
        for operation in &group.operations {
            if let Some(value) = operation_value(operation) {
                collect_container_occurrences(
                    group,
                    operation,
                    value,
                    &mut Vec::new(),
                    &mut occurrences,
                );
            }
        }
    }
    validate_container_occurrence_creators(&occurrences, &operations, root_containers)?;
    let ownership = validate_declared_container_owners(groups, &operations, &occurrences)?;
    for child in ownership.keys() {
        let mut seen = HashSet::new();
        let mut cursor = Some(*child);
        while let Some(container_id) = cursor {
            if !seen.insert(container_id) {
                return Err(FixtureError::new(format!(
                    "dynamic container ownership cycle at {container_id}"
                )));
            }
            cursor = ownership.get(container_id).copied();
        }
    }
    Ok(ownership)
}

fn validate_container_occurrence_creators(
    occurrences: &[ContainerOccurrence<'_>],
    operations: &HashMap<&str, (&Group, &Operation)>,
    root_containers: &HashMap<&str, ContainerKind>,
) -> Result<(), FixtureError> {
    for (_, _, _, id, kind) in occurrences {
        if root_containers.contains_key(id) {
            return Err(FixtureError::new(format!(
                "root container {id} cannot be published as an owned reference"
            )));
        }
        let Some((_, Operation::ContainerCreate { kind: created, .. })) = operations.get(id) else {
            return Err(FixtureError::new(format!(
                "{id} is not a valid owned dynamic container reference"
            )));
        };
        if created != kind {
            return Err(FixtureError::new(format!(
                "owned container {id} has a mismatched kind"
            )));
        }
    }
    Ok(())
}

fn validate_declared_container_owners<'a>(
    groups: &'a [Group],
    operations: &HashMap<&'a str, (&'a Group, &'a Operation)>,
    occurrences: &[ContainerOccurrence<'a>],
) -> Result<HashMap<&'a str, &'a str>, FixtureError> {
    let mut ownership = HashMap::<&str, &str>::new();
    for group in groups {
        for operation in &group.operations {
            let Operation::ContainerCreate { id, kind, owner } = operation else {
                continue;
            };
            let Some((owner_group, owner_operation)) = operations.get(owner.operation_id.as_str())
            else {
                return Err(FixtureError::new(format!(
                    "{id} has an unknown container owner operation"
                )));
            };
            let Some(_owner_value) = owned_value(owner_operation) else {
                return Err(FixtureError::new(format!(
                    "{id} has an invalid container owner operation"
                )));
            };
            if owner_group.id != group.id {
                return Err(FixtureError::new(format!(
                    "{id} publishes its owner in another group"
                )));
            }
            let owner_path = canonical_owner_path(&owner.path)?;
            let matching: Vec<_> = occurrences
                .iter()
                .filter(
                    |(found_group, found_operation, path, found_id, found_kind)| {
                        found_group.id == group.id
                            && found_operation.id() == owner.operation_id
                            && path == &owner_path
                            && *found_id == id
                            && *found_kind == *kind
                    },
                )
                .collect();
            let total = occurrences
                .iter()
                .filter(|(_, _, _, found_id, _)| *found_id == id)
                .count();
            if matching.len() != 1 || total != 1 {
                return Err(FixtureError::new(format!(
                    "{id} must have exactly one matching owner reference"
                )));
            }
            let owner_container = owner_operation.container_id().ok_or_else(|| {
                FixtureError::new(format!("{id} owner does not belong to a container"))
            })?;
            ownership.insert(id, owner_container);
        }
    }
    Ok(ownership)
}

#[derive(Clone, Copy)]
struct LocatedOperation<'a> {
    group: &'a Group,
    ordinal: usize,
    operation: &'a Operation,
}

fn compare_unsigned_decimal(left: &str, right: &str) -> Ordering {
    left.len()
        .cmp(&right.len())
        .then_with(|| left.as_bytes().cmp(right.as_bytes()))
}

fn group_heights<'a>(
    groups: &'a [Group],
    by_id: &HashMap<&'a str, &'a Group>,
) -> Result<HashMap<&'a str, usize>, FixtureError> {
    let mut heights = HashMap::new();
    while heights.len() < groups.len() {
        let mut changed = false;
        for group in groups {
            if heights.contains_key(group.id.as_str()) {
                continue;
            }
            let dependency_heights: Option<Vec<_>> = group
                .dependency_group_ids
                .iter()
                .map(|dependency| heights.get(dependency.as_str()).copied())
                .collect();
            let Some(dependency_heights) = dependency_heights else {
                continue;
            };
            let height = dependency_heights
                .into_iter()
                .max()
                .map_or(0, |height| height + 1);
            heights.insert(group.id.as_str(), height);
            changed = true;
        }
        if !changed {
            let unresolved = groups
                .iter()
                .find(|group| !heights.contains_key(group.id.as_str()))
                .map_or("unknown", |group| group.id.as_str());
            return Err(FixtureError::new(format!(
                "dependency cycle at {unresolved}"
            )));
        }
    }
    if heights.keys().any(|id| !by_id.contains_key(id)) {
        return Err(FixtureError::new("group height names an unknown group"));
    }
    Ok(heights)
}

fn compare_located(
    left: LocatedOperation<'_>,
    right: LocatedOperation<'_>,
    heights: &HashMap<&str, usize>,
) -> Ordering {
    heights
        .get(left.group.id.as_str())
        .cmp(&heights.get(right.group.id.as_str()))
        .then_with(|| {
            left.group
                .actor_id
                .as_bytes()
                .cmp(right.group.actor_id.as_bytes())
        })
        .then_with(|| compare_unsigned_decimal(&left.group.counter, &right.group.counter))
        .then_with(|| left.ordinal.cmp(&right.ordinal))
}

fn winning_operation<'a>(
    operations: impl Iterator<Item = LocatedOperation<'a>>,
    heights: &HashMap<&str, usize>,
) -> Option<LocatedOperation<'a>> {
    operations.max_by(|left, right| compare_located(*left, *right, heights))
}

fn tree_parent(operation: &Operation) -> Option<&str> {
    match operation {
        Operation::TreeInsert { parent_node_id, .. }
        | Operation::TreeMove { parent_node_id, .. } => parent_node_id.as_deref(),
        _ => None,
    }
}

fn selected_tree_placement<'a>(
    node_id: &str,
    candidates: &HashMap<&str, Vec<LocatedOperation<'a>>>,
    selected_indices: &HashMap<&str, usize>,
) -> Option<LocatedOperation<'a>> {
    candidates
        .get(node_id)
        .and_then(|placements| placements.get(*selected_indices.get(node_id).unwrap_or(&0)))
        .copied()
}

fn materialized_owner_operations<'a>(
    kind: ContainerKind,
    scoped: &[LocatedOperation<'a>],
    heights: &HashMap<&str, usize>,
    coverage: &HashMap<&str, HashSet<&'a str>>,
) -> HashSet<&'a str> {
    match kind {
        ContainerKind::Register => materialized_value(scoped, heights),
        ContainerKind::Set => materialized_set(scoped, coverage),
        ContainerKind::Map => materialized_map(scoped, heights, coverage),
        ContainerKind::Sequence => materialized_sequence(scoped, heights),
        ContainerKind::Tree => materialized_tree(scoped, heights),
        ContainerKind::Count | ContainerKind::Text => HashSet::new(),
    }
}

fn materialized_value<'a>(
    scoped: &[LocatedOperation<'a>],
    heights: &HashMap<&str, usize>,
) -> HashSet<&'a str> {
    winning_operation(
        scoped
            .iter()
            .copied()
            .filter(|item| matches!(item.operation, Operation::RegisterAssign { .. })),
        heights,
    )
    .map_or_else(HashSet::new, |winner| {
        HashSet::from([winner.operation.id()])
    })
}

fn materialized_set<'a>(
    scoped: &[LocatedOperation<'a>],
    coverage: &HashMap<&str, HashSet<&'a str>>,
) -> HashSet<&'a str> {
    let removed: HashSet<_> = scoped
        .iter()
        .flat_map(|item| match item.operation {
            Operation::SetRetract { id, .. } => coverage
                .get(id.as_str())
                .into_iter()
                .flatten()
                .copied()
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect();
    scoped
        .iter()
        .filter_map(|item| match item.operation {
            Operation::SetAdd { id, .. } if !removed.contains(id.as_str()) => Some(id.as_str()),
            _ => None,
        })
        .collect()
}

fn materialized_map<'a>(
    scoped: &[LocatedOperation<'a>],
    heights: &HashMap<&str, usize>,
    coverage: &HashMap<&str, HashSet<&'a str>>,
) -> HashSet<&'a str> {
    let removed: HashSet<_> = scoped
        .iter()
        .flat_map(|item| match item.operation {
            Operation::MapRetract { id, .. } => coverage
                .get(id.as_str())
                .into_iter()
                .flatten()
                .copied()
                .collect::<Vec<_>>(),
            _ => Vec::new(),
        })
        .collect();
    let mut winners = HashMap::<&str, LocatedOperation<'a>>::new();
    for item in scoped {
        let Operation::MapAssign { id, key, .. } = item.operation else {
            continue;
        };
        if removed.contains(id.as_str()) {
            continue;
        }
        let replace = winners
            .get(key.as_str())
            .is_none_or(|winner| compare_located(*winner, *item, heights).is_lt());
        if replace {
            winners.insert(key, *item);
        }
    }
    winners
        .into_values()
        .map(|winner| winner.operation.id())
        .collect()
}

fn visit_sequence_placements<'a>(
    anchor: Option<&str>,
    by_anchor: &HashMap<Option<&str>, Vec<LocatedOperation<'a>>>,
    winners: &HashMap<&str, LocatedOperation<'a>>,
    removed: &HashSet<&str>,
    visiting: &mut HashSet<&'a str>,
    materialized: &mut HashSet<&'a str>,
) {
    for placement in by_anchor.get(&anchor).into_iter().flatten() {
        if !visiting.insert(placement.operation.id()) {
            continue;
        }
        let element_id = match placement.operation {
            Operation::SequenceInsert { element_id, .. }
            | Operation::SequenceMove { element_id, .. } => element_id.as_str(),
            _ => continue,
        };
        if winners
            .get(element_id)
            .is_some_and(|winner| winner.operation.id() == placement.operation.id())
            && !removed.contains(element_id)
        {
            materialized.insert(element_id);
        }
        visit_sequence_placements(
            Some(placement.operation.id()),
            by_anchor,
            winners,
            removed,
            visiting,
            materialized,
        );
        visiting.remove(placement.operation.id());
    }
}

fn materialized_sequence<'a>(
    scoped: &[LocatedOperation<'a>],
    heights: &HashMap<&str, usize>,
) -> HashSet<&'a str> {
    let inserted: HashSet<_> = scoped
        .iter()
        .filter_map(|item| match item.operation {
            Operation::SequenceInsert { element_id, .. } => Some(element_id.as_str()),
            _ => None,
        })
        .collect();
    let removed: HashSet<_> = scoped
        .iter()
        .filter_map(|item| match item.operation {
            Operation::SequenceRetract { element_id, .. } => Some(element_id.as_str()),
            _ => None,
        })
        .collect();
    let mut winners = HashMap::new();
    let mut by_anchor = HashMap::<Option<&str>, Vec<LocatedOperation<'a>>>::new();
    for item in scoped {
        let (element_id, after_position_id) = match item.operation {
            Operation::SequenceInsert {
                element_id,
                after_position_id,
                ..
            }
            | Operation::SequenceMove {
                element_id,
                after_position_id,
                ..
            } => (element_id.as_str(), after_position_id.as_deref()),
            _ => continue,
        };
        if inserted.contains(element_id)
            && winners
                .get(element_id)
                .is_none_or(|winner| compare_located(*winner, *item, heights).is_lt())
        {
            winners.insert(element_id, *item);
        }
        by_anchor.entry(after_position_id).or_default().push(*item);
    }
    for placements in by_anchor.values_mut() {
        placements.sort_by(|left, right| compare_located(*right, *left, heights));
    }
    let mut materialized = HashSet::new();
    visit_sequence_placements(
        None,
        &by_anchor,
        &winners,
        &removed,
        &mut HashSet::new(),
        &mut materialized,
    );
    materialized
}

fn find_tree_cycle<'a>(
    nodes: &HashSet<&'a str>,
    candidates: &HashMap<&'a str, Vec<LocatedOperation<'a>>>,
    selected_indices: &HashMap<&'a str, usize>,
) -> Option<Vec<&'a str>> {
    for start in nodes {
        let mut path = Vec::new();
        let mut positions = HashMap::new();
        let mut cursor = Some(*start);
        while let Some(node_id) = cursor.filter(|node_id| nodes.contains(node_id)) {
            if let Some(position) = positions.insert(node_id, path.len()) {
                return Some(path[position..].to_vec());
            }
            path.push(node_id);
            cursor = selected_tree_placement(node_id, candidates, selected_indices)
                .and_then(|placement| tree_parent(placement.operation));
        }
    }
    None
}

fn materialized_tree<'a>(
    scoped: &[LocatedOperation<'a>],
    heights: &HashMap<&str, usize>,
) -> HashSet<&'a str> {
    let nodes: HashSet<_> = scoped
        .iter()
        .filter_map(|item| match item.operation {
            Operation::TreeInsert { node_id, .. } => Some(node_id.as_str()),
            _ => None,
        })
        .collect();
    let removed: HashSet<_> = scoped
        .iter()
        .filter_map(|item| match item.operation {
            Operation::TreeRetract { node_id, .. } => Some(node_id.as_str()),
            _ => None,
        })
        .collect();
    let mut candidates = HashMap::<&str, Vec<LocatedOperation<'a>>>::new();
    for item in scoped {
        let node_id = match item.operation {
            Operation::TreeInsert { node_id, .. } | Operation::TreeMove { node_id, .. } => {
                node_id.as_str()
            }
            _ => continue,
        };
        if nodes.contains(node_id) {
            candidates.entry(node_id).or_default().push(*item);
        }
    }
    for placements in candidates.values_mut() {
        placements.sort_by(|left, right| compare_located(*right, *left, heights));
    }
    let mut selected_indices: HashMap<_, _> =
        nodes.iter().copied().map(|node_id| (node_id, 0)).collect();
    while let Some(cycle) = find_tree_cycle(&nodes, &candidates, &selected_indices) {
        let loser = cycle
            .into_iter()
            .filter_map(|node_id| {
                selected_tree_placement(node_id, &candidates, &selected_indices)
                    .map(|placement| (node_id, placement))
            })
            .min_by(|(_, left), (_, right)| compare_located(*left, *right, heights));
        let Some((node_id, _)) = loser else {
            break;
        };
        *selected_indices.entry(node_id).or_default() += 1;
    }
    nodes
        .into_iter()
        .filter(|node_id| {
            let mut cursor = Some(*node_id);
            let mut seen = HashSet::new();
            while let Some(current) = cursor.filter(|current| seen.insert(*current)) {
                if removed.contains(current) {
                    return false;
                }
                cursor = selected_tree_placement(current, &candidates, &selected_indices)
                    .and_then(|placement| tree_parent(placement.operation));
            }
            true
        })
        .collect()
}

fn author_view<'a>(
    source: &'a Group,
    groups: &'a [Group],
    by_id: &HashMap<&'a str, &'a Group>,
) -> Result<Vec<LocatedOperation<'a>>, FixtureError> {
    let mut causal_groups = Vec::new();
    for candidate in groups {
        if depends_on(source, &candidate.id, by_id, &mut HashSet::new())? {
            causal_groups.push(candidate);
        }
    }
    let mut controls = HashMap::<&str, (&str, bool)>::new();
    for group in &causal_groups {
        let Some(Operation::GroupVisibilityAssign {
            group_id, visible, ..
        }) = group.operations.first()
        else {
            continue;
        };
        let replace = controls
            .get(group_id.as_str())
            .is_none_or(|(counter, _)| compare_unsigned_decimal(counter, &group.counter).is_lt());
        if replace {
            controls.insert(group_id, (&group.counter, *visible));
        }
    }
    Ok(causal_groups
        .into_iter()
        .filter(|group| {
            controls
                .get(group.id.as_str())
                .is_none_or(|(_, visible)| *visible)
        })
        .flat_map(|group| {
            group
                .operations
                .iter()
                .enumerate()
                .filter(|(_, operation)| {
                    !matches!(operation, Operation::GroupVisibilityAssign { .. })
                })
                .map(move |(ordinal, operation)| LocatedOperation {
                    group,
                    ordinal,
                    operation,
                })
        })
        .collect())
}

fn live_containers<'a>(
    view: &[LocatedOperation<'a>],
    roots: &HashMap<&'a str, ContainerKind>,
    heights: &HashMap<&str, usize>,
    coverage: &HashMap<&str, HashSet<&'a str>>,
) -> HashSet<&'a str> {
    let creates: HashMap<_, _> = view
        .iter()
        .filter_map(|item| match item.operation {
            Operation::ContainerCreate {
                id, kind, owner, ..
            } => Some((id.as_str(), (*kind, owner.operation_id.as_str()))),
            _ => None,
        })
        .collect();
    let mut active: HashSet<_> = roots.keys().copied().collect();
    loop {
        let mut added = Vec::new();
        for container_id in &active {
            let kind = roots
                .get(container_id)
                .copied()
                .or_else(|| creates.get(container_id).map(|(kind, _)| *kind));
            let Some(kind) = kind else {
                continue;
            };
            let scoped: Vec<_> = view
                .iter()
                .copied()
                .filter(|item| item.operation.container_id() == Some(*container_id))
                .collect();
            let materialized = materialized_owner_operations(kind, &scoped, heights, coverage);
            for (id, (_, owner)) in &creates {
                if !active.contains(id) && materialized.contains(owner) {
                    added.push(*id);
                }
            }
        }
        if added.is_empty() {
            return active;
        }
        active.extend(added);
    }
}

fn derive_retraction_coverage<'a>(
    groups: &'a [Group],
    by_id: &HashMap<&'a str, &'a Group>,
    roots: &HashMap<&'a str, ContainerKind>,
    heights: &HashMap<&str, usize>,
) -> Result<HashMap<&'a str, HashSet<&'a str>>, FixtureError> {
    let mut located: Vec<_> = groups
        .iter()
        .flat_map(|group| {
            group
                .operations
                .iter()
                .enumerate()
                .map(move |(ordinal, operation)| LocatedOperation {
                    group,
                    ordinal,
                    operation,
                })
        })
        .collect();
    located.sort_by(|left, right| compare_located(*left, *right, heights));
    let mut coverage = HashMap::<&str, HashSet<&str>>::new();
    for source in located {
        if !matches!(
            source.operation,
            Operation::SetRetract { .. } | Operation::MapRetract { .. }
        ) {
            continue;
        }
        let mut view = author_view(source.group, groups, by_id)?;
        view.extend(
            source.group.operations[..source.ordinal]
                .iter()
                .enumerate()
                .filter(|(_, operation)| {
                    !matches!(operation, Operation::GroupVisibilityAssign { .. })
                })
                .map(|(ordinal, operation)| LocatedOperation {
                    group: source.group,
                    ordinal,
                    operation,
                }),
        );
        let active = live_containers(&view, roots, heights, &coverage);
        let removed: HashSet<_> = view
            .iter()
            .filter_map(|item| match item.operation {
                Operation::SetRetract { id, .. } | Operation::MapRetract { id, .. } => {
                    coverage.get(id.as_str())
                }
                _ => None,
            })
            .flatten()
            .copied()
            .collect();
        let covered = view
            .iter()
            .filter(|item| {
                item.operation
                    .container_id()
                    .is_none_or(|container_id| active.contains(container_id))
            })
            .filter_map(|item| match (source.operation, item.operation) {
                (
                    Operation::SetRetract {
                        container_id,
                        value,
                        ..
                    },
                    Operation::SetAdd {
                        id,
                        container_id: found,
                        value: found_value,
                    },
                ) if found == container_id
                    && found_value == value
                    && !removed.contains(id.as_str()) =>
                {
                    Some(id.as_str())
                }
                (
                    Operation::MapRetract {
                        container_id, key, ..
                    },
                    Operation::MapAssign {
                        id,
                        container_id: found,
                        key: found_key,
                        ..
                    },
                ) if found == container_id
                    && found_key == key
                    && !removed.contains(id.as_str()) =>
                {
                    Some(id.as_str())
                }
                _ => None,
            })
            .collect();
        coverage.insert(source.operation.id(), covered);
    }
    Ok(coverage)
}

type LocatedOperations<'a> = HashMap<&'a str, LocatedOperation<'a>>;

fn reference_is_known<'a>(
    source: LocatedOperation<'a>,
    target: LocatedOperation<'a>,
    groups: &HashMap<&'a str, &'a Group>,
) -> Result<bool, FixtureError> {
    if source.group.id == target.group.id {
        Ok(target.ordinal < source.ordinal)
    } else {
        depends_on(source.group, &target.group.id, groups, &mut HashSet::new())
    }
}

fn validate_container_reference<'a>(
    source: LocatedOperation<'a>,
    id: &str,
    operations: &LocatedOperations<'a>,
    groups: &HashMap<&'a str, &'a Group>,
    roots: &HashMap<&str, ContainerKind>,
) -> Result<(), FixtureError> {
    if roots.contains_key(id) {
        return Ok(());
    }
    let creator = operations.get(id).copied().ok_or_else(|| {
        FixtureError::new(format!(
            "{} names unknown target container {id}",
            source.operation.id()
        ))
    })?;
    if !reference_is_known(source, creator, groups)? {
        return Err(FixtureError::new(format!(
            "{} names noncausal target container {id}",
            source.operation.id()
        )));
    }
    if !matches!(creator.operation, Operation::ContainerCreate { .. }) {
        return Err(FixtureError::new(format!(
            "{} names a non-container target container {id}",
            source.operation.id()
        )));
    }
    Ok(())
}

fn validate_live_target<'a>(
    source: LocatedOperation<'a>,
    container_id: &'a str,
    operations: &LocatedOperations<'a>,
    roots: &HashMap<&str, ContainerKind>,
    ownership: &HashMap<&'a str, &'a str>,
    live_at_group_start: &HashMap<&str, HashSet<&'a str>>,
) -> Result<(), FixtureError> {
    if roots.contains_key(container_id) {
        return Ok(());
    }
    let live = live_at_group_start
        .get(source.group.id.as_str())
        .ok_or_else(|| FixtureError::new("authored group has no author view"))?;
    if live.contains(container_id) {
        return Ok(());
    }
    let mut cursor = container_id;
    let mut seen = HashSet::new();
    while !roots.contains_key(cursor) && !live.contains(cursor) {
        if !seen.insert(cursor) {
            break;
        }
        let creator = operations.get(cursor).copied().ok_or_else(|| {
            FixtureError::new(format!(
                "{} targets container {container_id} without a creator",
                source.operation.id()
            ))
        })?;
        if creator.group.id != source.group.id || creator.ordinal >= source.ordinal {
            return Err(FixtureError::new(format!(
                "{} targets container {container_id} that is not live in its author view",
                source.operation.id()
            )));
        }
        cursor = ownership.get(cursor).copied().ok_or_else(|| {
            FixtureError::new(format!(
                "{} targets container {container_id} without a live ownership root",
                source.operation.id()
            ))
        })?;
    }
    if roots.contains_key(cursor) || live.contains(cursor) {
        Ok(())
    } else {
        Err(FixtureError::new(format!(
            "{} targets container {container_id} without a live ownership root",
            source.operation.id()
        )))
    }
}

fn validate_value_container_references<'a>(
    source: LocatedOperation<'a>,
    operations: &LocatedOperations<'a>,
    groups: &HashMap<&'a str, &'a Group>,
    roots: &HashMap<&str, ContainerKind>,
) -> Result<(), FixtureError> {
    let Some(value) = operation_value(source.operation) else {
        return Ok(());
    };
    let mut occurrences = Vec::new();
    collect_container_occurrences(
        source.group,
        source.operation,
        value,
        &mut Vec::new(),
        &mut occurrences,
    );
    occurrences.into_iter().try_for_each(|(_, _, _, id, _)| {
        validate_container_reference(source, id, operations, groups, roots)
    })
}

fn validate_composition_references<'a>(
    groups: &'a [Group],
    by_id: &HashMap<&'a str, &'a Group>,
    roots: &HashMap<&'a str, ContainerKind>,
    ownership: &HashMap<&'a str, &'a str>,
) -> Result<(), FixtureError> {
    let operations: LocatedOperations<'_> = groups
        .iter()
        .flat_map(|group| {
            group
                .operations
                .iter()
                .enumerate()
                .map(move |(ordinal, operation)| {
                    (
                        operation.id(),
                        LocatedOperation {
                            group,
                            ordinal,
                            operation,
                        },
                    )
                })
        })
        .collect();
    let heights = group_heights(groups, by_id)?;
    let retraction_coverage = derive_retraction_coverage(groups, by_id, roots, &heights)?;
    let mut live_at_group_start = HashMap::new();
    for group in groups {
        if group
            .operations
            .iter()
            .any(|operation| !matches!(operation, Operation::GroupVisibilityAssign { .. }))
        {
            let view = author_view(group, groups, by_id)?;
            live_at_group_start.insert(
                group.id.as_str(),
                live_containers(&view, roots, &heights, &retraction_coverage),
            );
        }
    }
    for source in operations.values().copied() {
        if let Some(container_id) = source.operation.container_id() {
            validate_container_reference(source, container_id, &operations, by_id, roots)?;
            validate_live_target(
                source,
                container_id,
                &operations,
                roots,
                ownership,
                &live_at_group_start,
            )?;
        }
        validate_value_container_references(source, &operations, by_id, roots)?;
    }
    Ok(())
}

fn validate_operation<'a>(
    group: &Group,
    operation: &'a Operation,
    ordinal: usize,
    containers: &HashMap<&str, ContainerKind>,
    operation_ids: &mut HashSet<&'a str>,
) -> Result<(), FixtureError> {
    let expected = format!("{}:{}:{ordinal}", group.actor_id, group.counter);
    if operation.id() != expected {
        return Err(FixtureError::new(format!(
            "operation {} does not match its group and ordinal",
            operation.id()
        )));
    }
    if !operation_ids.insert(operation.id()) {
        return Err(FixtureError::new(format!(
            "duplicate operation {}",
            operation.id()
        )));
    }
    if let Some((container_id, kind)) = container_and_kind(operation) {
        let actual = containers.get(container_id).ok_or_else(|| {
            FixtureError::new(format!(
                "operation {} names an unknown container",
                operation.id()
            ))
        })?;
        if *actual != kind {
            return Err(FixtureError::new(format!(
                "operation {} has the wrong container kind",
                operation.id()
            )));
        }
    }
    if let Operation::SequenceInsert { id, element_id, .. } = operation {
        if id != element_id {
            return Err(FixtureError::new(format!(
                "sequence insertion {id} must derive its element id"
            )));
        }
    }
    if let Operation::TreeInsert { id, node_id, .. } = operation {
        if id != node_id {
            return Err(FixtureError::new(format!(
                "tree insertion {id} must derive its node id"
            )));
        }
    }
    validate_values(operation)
}

fn validate_controls<'a>(
    all_groups: &'a [Group],
    groups: &HashMap<&'a str, &'a Group>,
) -> Result<(), FixtureError> {
    for group in all_groups {
        depends_on(group, "__cycle_check__", groups, &mut HashSet::new())?;
        let Some(Operation::GroupVisibilityAssign { group_id, .. }) = group.operations.first()
        else {
            continue;
        };
        let target_group = groups.get(group_id.as_str()).ok_or_else(|| {
            FixtureError::new(format!("visibility group {} has unknown target", group.id))
        })?;
        if target_group
            .operations
            .iter()
            .any(|operation| matches!(operation, Operation::GroupVisibilityAssign { .. }))
        {
            return Err(FixtureError::new(format!(
                "visibility group {} targets another visibility group",
                group.id
            )));
        }
        if target_group.actor_id != group.actor_id {
            return Err(FixtureError::new(format!(
                "visibility group {} crosses actor sessions",
                group.id
            )));
        }
        if !depends_on(group, group_id, groups, &mut HashSet::new())? {
            return Err(FixtureError::new(format!(
                "visibility target {group_id} does not causally precede {}",
                group.id
            )));
        }
    }
    Ok(())
}

fn depends_on<'a>(
    group: &'a Group,
    target: &str,
    groups: &HashMap<&'a str, &'a Group>,
    visiting: &mut HashSet<&'a str>,
) -> Result<bool, FixtureError> {
    if group
        .dependency_group_ids
        .iter()
        .any(|dependency| dependency == target)
    {
        return Ok(true);
    }
    if !visiting.insert(group.id.as_str()) {
        return Err(FixtureError::new(format!(
            "dependency cycle at {}",
            group.id
        )));
    }
    for dependency in &group.dependency_group_ids {
        let dependency_group = groups
            .get(dependency.as_str())
            .ok_or_else(|| FixtureError::new(format!("unknown dependency {dependency}")))?;
        if depends_on(dependency_group, target, groups, visiting)? {
            visiting.remove(group.id.as_str());
            return Ok(true);
        }
    }
    visiting.remove(group.id.as_str());
    Ok(false)
}

pub(crate) fn evaluate(
    scenario: &Scenario,
    delivery: &[String],
) -> Result<Value, merge::EngineError> {
    let mut engine = merge::Engine::new(&scenario.epoch, &scenario.containers)?;
    let definitions: HashMap<&str, &Group> = scenario
        .groups
        .iter()
        .map(|group| (group.id.as_str(), group))
        .collect();
    for id in delivery {
        let group = definitions
            .get(id.as_str())
            .ok_or_else(|| merge::EngineError::UnknownGroup(id.clone()))?;
        engine.deliver(group)?;
    }
    Ok(engine.observe())
}
