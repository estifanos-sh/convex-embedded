#![expect(
    dead_code,
    unused_imports,
    reason = "shared by several test crates, each using a subset"
)]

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

/// Every `.json` fixture under `protocol/merge/{directory}`, relative to the corpus root and in
/// UTF-8 byte order, so every reader walks one corpus in one order.
pub(crate) fn fixtures(directory: &str) -> Vec<String> {
    fn walk(root: &std::path::Path, at: &std::path::Path, out: &mut Vec<String>) {
        for entry in
            std::fs::read_dir(at).unwrap_or_else(|error| panic!("{}: {error}", at.display()))
        {
            let path = entry.expect("corpus entry").path();
            if path.is_dir() {
                walk(root, &path, out);
            } else if path
                .extension()
                .is_some_and(|extension| extension == "json")
            {
                let relative = path.strip_prefix(root).expect("corpus path");
                out.push(
                    relative
                        .to_str()
                        .expect("UTF-8 corpus path")
                        .replace('\\', "/"),
                );
            }
        }
    }
    let root = std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("../../protocol/merge");
    let mut out = Vec::new();
    walk(&root, &root.join(directory), &mut out);
    out.sort_unstable_by(|left, right| left.as_bytes().cmp(right.as_bytes()));
    assert!(
        !out.is_empty(),
        "protocol/merge/{directory} has no fixtures"
    );
    out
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
        for operation in self.groups.iter().flat_map(|group| &group.operations) {
            validate_values(operation)?;
        }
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

fn validate_values(operation: &Operation) -> Result<(), FixtureError> {
    let value_result = match operation {
        Operation::CellAssign { value, .. }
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

#[derive(Clone, Copy)]
struct LocatedOperation<'a> {
    group: &'a Group,
    ordinal: usize,
    operation: &'a Operation,
}

pub(crate) fn evaluate(
    scenario: &Scenario,
    delivery: &[String],
) -> Result<Value, merge::EngineError> {
    Ok(engine(
        &scenario.epoch,
        &scenario.containers,
        &scenario.groups,
        delivery,
    )?
    .observe())
}

/// The engine that delivers `delivery`, named from `groups`, in order: the one scenario loop every
/// Rust fixture runner shares.
pub(crate) fn engine(
    epoch: &str,
    containers: &[Container],
    groups: &[Group],
    delivery: &[String],
) -> Result<merge::Engine, merge::EngineError> {
    let mut engine = merge::Engine::new(epoch, containers)?;
    let definitions: HashMap<&str, &Group> = groups
        .iter()
        .map(|group| (group.id.as_str(), group))
        .collect();
    for id in delivery {
        let group = definitions
            .get(id.as_str())
            .unwrap_or_else(|| panic!("delivery names unknown group {id}"));
        engine.deliver(group)?;
    }
    Ok(engine)
}
