use std::collections::{BTreeMap, BTreeSet};

use crate::protocol::{CanonicalValue, Group, Operation};
use num_bigint::BigUint;
use serde::Deserialize;

const LIMITS_JSON: &str = include_str!("../../../protocol/crdt/v1/limits.json");

#[derive(Deserialize)]
struct LimitsFile {
    format: String,
    #[serde(rename = "rejectionCode")]
    rejection_code: String,
    limits: BTreeMap<String, LimitRule>,
    #[serde(rename = "legacyOracleLimits")]
    legacy_oracle_limits: Option<LegacyOracleLimits>,
}

#[derive(Deserialize)]
struct LegacyOracleLimits {
    status: String,
    limits: BTreeMap<String, LimitRule>,
}

#[derive(Deserialize)]
struct LimitRule {
    maximum: serde_json::Value,
}

pub(crate) struct Limits(LimitsFile);

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct LimitExceeded;

impl Limits {
    pub(crate) fn load() -> Result<Self, LimitExceeded> {
        let parsed: LimitsFile = serde_json::from_str(LIMITS_JSON).map_err(|_| LimitExceeded)?;
        if parsed.format != "convex-crdt-limits/v1" || parsed.rejection_code != "limitExceeded" {
            return Err(LimitExceeded);
        }
        if parsed
            .legacy_oracle_limits
            .as_ref()
            .is_some_and(|legacy| legacy.status != "nonnormative-readable-oracle-only")
        {
            return Err(LimitExceeded);
        }
        Ok(Self(parsed))
    }

    pub(crate) fn number(&self, name: &str) -> Result<usize, LimitExceeded> {
        self.0
            .limits
            .get(name)
            .or_else(|| {
                self.0
                    .legacy_oracle_limits
                    .as_ref()
                    .and_then(|legacy| legacy.limits.get(name))
            })
            .and_then(|rule| rule.maximum.as_u64())
            .and_then(|value| usize::try_from(value).ok())
            .ok_or(LimitExceeded)
    }

    fn unsigned(&self, name: &str) -> Result<u128, LimitExceeded> {
        self.0
            .limits
            .get(name)
            .or_else(|| {
                self.0
                    .legacy_oracle_limits
                    .as_ref()
                    .and_then(|legacy| legacy.limits.get(name))
            })
            .and_then(|rule| rule.maximum.as_str())
            .and_then(|value| value.parse().ok())
            .ok_or(LimitExceeded)
    }

    pub(crate) fn enforce_number(&self, name: &str, actual: usize) -> Result<(), LimitExceeded> {
        if actual > self.number(name)? {
            Err(LimitExceeded)
        } else {
            Ok(())
        }
    }

    fn enforce_unsigned(&self, name: &str, actual: &str) -> Result<(), LimitExceeded> {
        let value: u128 = actual.parse().map_err(|_| LimitExceeded)?;
        if value > self.unsigned(name)? {
            Err(LimitExceeded)
        } else {
            Ok(())
        }
    }

    pub(crate) fn measure_group(&self, group: &Group) -> Result<(), LimitExceeded> {
        self.enforce_number("operationsPerGroup", group.operations.len())?;
        self.enforce_number(
            "dependencyGroupIdsPerGroup",
            group.dependency_group_ids.len(),
        )?;
        self.enforce_number("actorUtf8Bytes", group.actor_id.len())?;
        self.enforce_unsigned("counter", &group.counter)?;
        self.enforce_unsigned("epoch", &group.epoch)?;

        let mut meter = Meter::new(self);
        meter.identifier(&group.id)?;
        meter.variable(&group.counter);
        meter.variable(&group.epoch);
        meter.variable(&group.actor_id);
        for dependency in &group.dependency_group_ids {
            meter.identifier(dependency)?;
        }
        for operation in &group.operations {
            meter.operation(operation)?;
        }
        self.enforce_number("containersTouchedPerGroup", meter.touched.len())?;
        self.enforce_number("canonicalValueNodesPerGroup", meter.canonical_value_nodes)?;
        self.enforce_number(
            "decodedAuthoredContentBytesPerGroup",
            meter.authored_content_bytes,
        )?;
        self.enforce_number("textScalarsPerGroup", meter.text_scalars)?;
        self.enforce_number("referencedIdsPerGroup", meter.referenced_ids)
    }
}

struct Meter<'a> {
    limits: &'a Limits,
    authored_content_bytes: usize,
    canonical_value_nodes: usize,
    referenced_ids: usize,
    text_scalars: usize,
    touched: BTreeSet<String>,
}

impl<'a> Meter<'a> {
    fn new(limits: &'a Limits) -> Self {
        Self {
            limits,
            authored_content_bytes: 0,
            canonical_value_nodes: 0,
            referenced_ids: 0,
            text_scalars: 0,
            touched: BTreeSet::new(),
        }
    }

    fn add(&mut self, value: usize) -> Result<(), LimitExceeded> {
        self.authored_content_bytes = self
            .authored_content_bytes
            .checked_add(value)
            .ok_or(LimitExceeded)?;
        Ok(())
    }

    fn variable(&mut self, value: &str) {
        self.authored_content_bytes = self.authored_content_bytes.saturating_add(value.len());
    }

    fn identifier(&mut self, value: &str) -> Result<(), LimitExceeded> {
        self.limits
            .enforce_number("identifierUtf8Bytes", value.len())?;
        self.variable(value);
        Ok(())
    }

    fn key(&mut self, value: &str) -> Result<(), LimitExceeded> {
        self.limits
            .enforce_number("mapAndObjectKeyUtf8Bytes", value.len())?;
        self.variable(value);
        Ok(())
    }

    fn integer(&mut self, value: &str) -> Result<(), LimitExceeded> {
        let magnitude = value.strip_prefix('-').unwrap_or(value);
        let digits = magnitude.len();
        self.limits.enforce_number("integerDecimalDigits", digits)?;
        let magnitude_bytes = BigUint::parse_bytes(magnitude.as_bytes(), 10)
            .ok_or(LimitExceeded)?
            .to_bytes_be()
            .len();
        self.limits
            .enforce_number("integerMagnitudeBytes", magnitude_bytes)?;
        self.variable(value);
        Ok(())
    }

    fn references(&mut self, values: &[String]) -> Result<(), LimitExceeded> {
        self.limits
            .enforce_number("referencedIdsPerOperation", values.len())?;
        self.referenced_ids = self
            .referenced_ids
            .checked_add(values.len())
            .ok_or(LimitExceeded)?;
        for value in values {
            self.identifier(value)?;
        }
        Ok(())
    }

    fn value(&mut self, value: &CanonicalValue, depth: usize) -> Result<(), LimitExceeded> {
        self.canonical_value_nodes = self
            .canonical_value_nodes
            .checked_add(1)
            .ok_or(LimitExceeded)?;
        match value {
            CanonicalValue::Null => Ok(()),
            CanonicalValue::Boolean { .. } => self.add(1),
            CanonicalValue::String { value } => {
                self.variable(value);
                Ok(())
            }
            CanonicalValue::Integer { value } => self.integer(value),
            CanonicalValue::Float { .. } => self.add(8),
            CanonicalValue::Bytes { base64 } => {
                let padding = base64
                    .bytes()
                    .rev()
                    .take_while(|byte| *byte == b'=')
                    .count();
                let decoded = base64
                    .len()
                    .checked_div(4)
                    .and_then(|groups| groups.checked_mul(3))
                    .and_then(|bytes| bytes.checked_sub(padding))
                    .ok_or(LimitExceeded)?;
                self.limits
                    .enforce_number("decodedByteStringBytesPerLeaf", decoded)?;
                self.add(decoded)
            }
            CanonicalValue::Container {
                container_id: id, ..
            } => self.identifier(id),
            CanonicalValue::Array { items } => {
                let nested = depth.checked_add(1).ok_or(LimitExceeded)?;
                self.limits.enforce_number("valueNesting", nested)?;
                self.limits.enforce_number("arrayItems", items.len())?;
                for item in items {
                    self.value(item, nested)?;
                }
                Ok(())
            }
            CanonicalValue::Object { entries } => {
                let nested = depth.checked_add(1).ok_or(LimitExceeded)?;
                self.limits.enforce_number("valueNesting", nested)?;
                self.limits.enforce_number("objectEntries", entries.len())?;
                for entry in entries {
                    self.key(&entry.key)?;
                    self.value(&entry.value, nested)?;
                }
                Ok(())
            }
        }
    }

    #[expect(clippy::too_many_lines)]
    fn operation(&mut self, operation: &Operation) -> Result<(), LimitExceeded> {
        self.identifier(operation.id())?;
        if let Some(container_id) = operation.container_id() {
            self.identifier(container_id)?;
            self.touched.insert(container_id.to_owned());
        }
        match operation {
            Operation::ContainerCreate { id, owner, .. } => {
                self.touched.insert(id.clone());
                self.identifier(&owner.operation_id)?;
                self.limits
                    .enforce_number("valueNesting", owner.path.len())?;
                for segment in &owner.path {
                    let value = serde_json::to_value(segment).map_err(|_| LimitExceeded)?;
                    if let Some(key) = value.get("key").and_then(serde_json::Value::as_str) {
                        self.key(key)?;
                    } else if let Some(index) =
                        value.get("index").and_then(serde_json::Value::as_str)
                    {
                        self.integer(index)?;
                    } else {
                        return Err(LimitExceeded);
                    }
                }
            }
            Operation::RegisterAssign { value, .. }
            | Operation::SetAdd { value, .. }
            | Operation::SetRetract { value, .. } => {
                self.value(value, 0)?;
            }
            Operation::CountAdd { delta, .. } => self.integer(delta)?,
            Operation::MapAssign { key, value, .. } => {
                self.key(key)?;
                self.value(value, 0)?;
            }
            Operation::MapRetract { key, .. } => {
                self.key(key)?;
            }
            Operation::SequenceInsert {
                element_id,
                after_position_id,
                value,
                ..
            } => {
                self.identifier(element_id)?;
                if let Some(anchor) = after_position_id {
                    self.identifier(anchor)?;
                }
                self.value(value, 0)?;
            }
            Operation::SequenceMove {
                element_id,
                after_position_id,
                ..
            } => {
                self.identifier(element_id)?;
                if let Some(anchor) = after_position_id {
                    self.identifier(anchor)?;
                }
            }
            Operation::SequenceRetract { element_id, .. } => self.identifier(element_id)?,
            Operation::TextInsert {
                after_scalar_id: after,
                text,
                ..
            } => {
                if let Some(anchor) = after {
                    self.identifier(anchor)?;
                }
                let scalars = text.chars().count();
                self.limits
                    .enforce_number("textScalarsPerOperation", scalars)?;
                self.text_scalars = self
                    .text_scalars
                    .checked_add(scalars)
                    .ok_or(LimitExceeded)?;
                self.variable(text);
            }
            Operation::TextRetract {
                scalar_ids: items, ..
            } => self.references(items)?,
            Operation::TextMarkAssign {
                scalar_ids: items,
                key,
                value,
                ..
            } => {
                self.references(items)?;
                self.key(key)?;
                self.value(value, 0)?;
            }
            Operation::TextMarkRetract {
                scalar_ids: items,
                key,
                ..
            } => {
                self.references(items)?;
                self.key(key)?;
            }
            Operation::TreeInsert {
                node_id,
                parent_node_id,
                after_position_id,
                value,
                ..
            } => {
                self.identifier(node_id)?;
                if let Some(parent_node_id) = parent_node_id {
                    self.identifier(parent_node_id)?;
                }
                if let Some(anchor) = after_position_id {
                    self.identifier(anchor)?;
                }
                self.value(value, 0)?;
            }
            Operation::TreeMove {
                node_id,
                parent_node_id,
                after_position_id,
                ..
            } => {
                self.identifier(node_id)?;
                if let Some(parent_node_id) = parent_node_id {
                    self.identifier(parent_node_id)?;
                }
                if let Some(anchor) = after_position_id {
                    self.identifier(anchor)?;
                }
            }
            Operation::TreeRetract { node_id, .. } => self.identifier(node_id)?,
            Operation::GroupVisibilityAssign {
                group_id: target, ..
            } => self.identifier(target)?,
        }
        Ok(())
    }
}
