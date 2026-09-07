use std::{
    cmp::Ordering,
    collections::{BTreeMap, BTreeSet},
};

use crate::protocol::{
    DeliveryOutcome, Group, Operation, RejectionCode, Scenario, SettlementKind, TransitionScenario,
};
use serde_json::Value;

use crate::{
    codec_reference,
    limits_reference::{LimitExceeded, Limits},
};
use convex_crdt as reference;

#[derive(Clone)]
struct PendingGroup {
    bytes: Vec<u8>,
    group: Group,
}

#[derive(Clone)]
enum DurableSettlement {
    Applied { bytes: Vec<u8> },
    Rejected { bytes: Vec<u8>, code: RejectionCode },
}

impl DurableSettlement {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Applied { bytes } | Self::Rejected { bytes, .. } => bytes,
        }
    }

    fn duplicate_outcome(&self) -> DeliveryOutcome {
        match self {
            Self::Applied { .. } => DeliveryOutcome::Duplicate {
                settlement: SettlementKind::Applied,
                code: None,
            },
            Self::Rejected { code, .. } => DeliveryOutcome::Duplicate {
                settlement: SettlementKind::Rejected,
                code: Some(*code),
            },
        }
    }
}

/// A deliberately slow, test-only delivery subject whose durable state is the
/// applied, pending, and settled group maps. It accepts bytes so malformed
/// input is rejected before any durable state can change.
#[derive(Clone)]
pub(crate) struct StatefulSubject {
    transition: TransitionScenario,
    applied: BTreeMap<String, Group>,
    pending: BTreeMap<String, PendingGroup>,
    settlements: BTreeMap<String, DurableSettlement>,
}

impl StatefulSubject {
    pub(crate) fn new(transition: TransitionScenario) -> Self {
        Self {
            transition,
            applied: BTreeMap::new(),
            pending: BTreeMap::new(),
            settlements: BTreeMap::new(),
        }
    }

    pub(crate) fn reopen(&self) -> Self {
        self.clone()
    }

    pub(crate) fn deliver(
        &mut self,
        bytes: &[u8],
    ) -> Result<DeliveryOutcome, codec_reference::CodecError> {
        let group = match codec_reference::decode_group(bytes) {
            Ok(group) => group,
            Err(codec_reference::CodecError::LimitExceeded) => {
                return Ok(DeliveryOutcome::Rejected {
                    code: RejectionCode::LimitExceeded,
                });
            }
            Err(error) => return Err(error),
        };

        if let Some(settlement) = self.settlements.get(&group.id) {
            return Ok(if settlement.bytes() == bytes {
                settlement.duplicate_outcome()
            } else {
                identity_conflict()
            });
        }
        if let Some(pending) = self.pending.get(&group.id) {
            return Ok(if pending.bytes == bytes {
                DeliveryOutcome::Pending
            } else {
                identity_conflict()
            });
        }
        if group.epoch != self.transition.epoch {
            self.settlements.insert(
                group.id.clone(),
                DurableSettlement::Rejected {
                    bytes: bytes.to_vec(),
                    code: RejectionCode::StaleEpoch,
                },
            );
            return Ok(DeliveryOutcome::Rejected {
                code: RejectionCode::StaleEpoch,
            });
        }
        if !self.dependency_group_ids_are_applied(&group) {
            let limits = Limits::load().map_err(|_| codec_reference::CodecError::LimitExceeded)?;
            if limits
                .enforce_number("pendingGroupsPerField", self.pending.len() + 1)
                .is_err()
            {
                return Ok(self.reject_limit(group.id, bytes));
            }
            self.pending.insert(
                group.id.clone(),
                PendingGroup {
                    bytes: bytes.to_vec(),
                    group,
                },
            );
            return Ok(DeliveryOutcome::Pending);
        }

        let limits = Limits::load().map_err(|_| codec_reference::CodecError::LimitExceeded)?;
        let activation = self.activation(&group, &limits);
        let Ok(activation) = activation else {
            return Ok(self.reject_limit(group.id, bytes));
        };
        if self.meter_tree(&group, &activation, &limits).is_err() {
            return Ok(self.reject_limit(group.id, bytes));
        }
        let staged: Option<Vec<_>> = activation
            .iter()
            .map(|id| self.pending.get(id).cloned())
            .collect();
        let Some(staged) = staged else {
            return Err(codec_reference::CodecError::NonCanonical);
        };
        self.apply(group, bytes.to_vec());
        let mut activated = Vec::with_capacity(activation.len());
        for (id, pending) in activation.into_iter().zip(staged) {
            self.pending.remove(&id);
            self.apply(pending.group, pending.bytes);
            activated.push(id);
        }
        activated.sort();
        Ok(DeliveryOutcome::Applied { activated })
    }

    pub(crate) fn observe(&self) -> Value {
        let groups: Vec<_> = self.applied.values().cloned().collect();
        let delivery: Vec<_> = self.applied.keys().cloned().collect();
        let scenario = Scenario {
            format: "convex-crdt-scenario/v1".to_owned(),
            law: self.transition.laws[0].clone(),
            name: self.transition.name.clone(),
            epoch: self.transition.epoch.clone(),
            containers: self.transition.containers.clone(),
            groups,
            deliveries: Vec::new(),
            prefixes: Vec::new(),
            expected: Value::Object(serde_json::Map::new()),
        };
        reference::evaluate(&scenario, &delivery)
    }

    fn dependency_group_ids_are_applied(&self, group: &Group) -> bool {
        group
            .dependency_group_ids
            .iter()
            .all(|dependency| self.applied.contains_key(dependency))
    }

    fn apply(&mut self, group: Group, bytes: Vec<u8>) {
        let id = group.id.clone();
        self.applied.insert(id.clone(), group);
        self.settlements
            .insert(id, DurableSettlement::Applied { bytes });
    }

    fn reject_limit(&mut self, id: String, bytes: &[u8]) -> DeliveryOutcome {
        self.settlements.insert(
            id,
            DurableSettlement::Rejected {
                bytes: bytes.to_vec(),
                code: RejectionCode::LimitExceeded,
            },
        );
        DeliveryOutcome::Rejected {
            code: RejectionCode::LimitExceeded,
        }
    }

    fn activation(&self, root: &Group, limits: &Limits) -> Result<Vec<String>, LimitExceeded> {
        let mut known: BTreeSet<_> = self.applied.keys().cloned().collect();
        known.insert(root.id.clone());
        let mut remaining: BTreeSet<_> = self.pending.keys().cloned().collect();
        let mut activated = Vec::new();
        loop {
            let eligible: Vec<_> = self
                .pending
                .iter()
                .filter(|(id, pending)| {
                    remaining.contains(*id)
                        && pending
                            .group
                            .dependency_group_ids
                            .iter()
                            .all(|dependency| known.contains(dependency))
                })
                .map(|(id, _)| id.clone())
                .collect();
            if eligible.is_empty() {
                break;
            }
            for id in eligible {
                remaining.remove(&id);
                known.insert(id.clone());
                activated.push(id);
                limits.enforce_number("dependencyActivationsPerDelivery", activated.len())?;
            }
        }
        Ok(activated)
    }

    fn meter_tree(
        &self,
        root: &Group,
        activation: &[String],
        limits: &Limits,
    ) -> Result<(), LimitExceeded> {
        let tree_containers: BTreeSet<_> = self
            .transition
            .containers
            .iter()
            .filter(|container_id| container_id.kind == crate::protocol::ContainerKind::Tree)
            .map(|container_id| container_id.id.as_str())
            .collect();
        let activated: Vec<_> = activation
            .iter()
            .filter_map(|id| self.pending.get(id).map(|pending| &pending.group))
            .collect();
        let incoming: Vec<_> = std::iter::once(root).chain(activated).collect();
        let touched: BTreeSet<_> = incoming
            .iter()
            .flat_map(|group| group.operations.iter().filter_map(Operation::container_id))
            .filter(|container_id| tree_containers.contains(container_id))
            .collect();
        if touched.is_empty() {
            return Ok(());
        }
        let groups: Vec<_> = self.applied.values().chain(incoming).collect();
        for container_id in touched {
            meter_tree_container(&groups, container_id, limits)?;
        }
        Ok(())
    }
}

#[derive(Clone, Copy)]
struct Placement<'a> {
    group: &'a Group,
    ordinal: usize,
    parent_node_id: Option<&'a str>,
}

fn compare_decimal(left: &str, right: &str) -> Ordering {
    left.len()
        .cmp(&right.len())
        .then_with(|| left.as_bytes().cmp(right.as_bytes()))
}

fn placement_cmp(
    left: Placement<'_>,
    right: Placement<'_>,
    heights: &BTreeMap<&str, usize>,
) -> Ordering {
    heights[&left.group.id.as_str()]
        .cmp(&heights[&right.group.id.as_str()])
        .then_with(|| {
            left.group
                .actor_id
                .as_bytes()
                .cmp(right.group.actor_id.as_bytes())
        })
        .then_with(|| compare_decimal(&left.group.counter, &right.group.counter))
        .then_with(|| left.ordinal.cmp(&right.ordinal))
}

fn group_heights<'a>(groups: &[&'a Group]) -> BTreeMap<&'a str, usize> {
    let mut heights = BTreeMap::new();
    loop {
        let before = heights.len();
        for group in groups {
            if heights.contains_key(group.id.as_str()) {
                continue;
            }
            let dependency_heights: Option<Vec<_>> = group
                .dependency_group_ids
                .iter()
                .map(|dependency| heights.get(dependency.as_str()).copied())
                .collect();
            if let Some(dependency_group_ids) = dependency_heights {
                heights.insert(
                    group.id.as_str(),
                    dependency_group_ids
                        .into_iter()
                        .max()
                        .map_or(0, |value| value + 1),
                );
            }
        }
        if heights.len() == groups.len() || heights.len() == before {
            return heights;
        }
    }
}

fn meter_tree_container(
    groups: &[&Group],
    container_id: &str,
    limits: &Limits,
) -> Result<(), LimitExceeded> {
    let heights = group_heights(groups);
    let mut values = BTreeSet::new();
    let mut selected = BTreeMap::<&str, Placement<'_>>::new();
    for group in groups {
        for (ordinal, operation) in group.operations.iter().enumerate() {
            let (node_id, parent_node_id) = match operation {
                Operation::TreeInsert {
                    container_id: found,
                    node_id,
                    parent_node_id,
                    ..
                } if found == container_id => {
                    values.insert(node_id.as_str());
                    (node_id.as_str(), parent_node_id.as_deref())
                }
                Operation::TreeMove {
                    container_id: found,
                    node_id,
                    parent_node_id,
                    ..
                } if found == container_id => (node_id.as_str(), parent_node_id.as_deref()),
                _ => continue,
            };
            let candidate = Placement {
                group,
                ordinal,
                parent_node_id,
            };
            if selected
                .get(node_id)
                .is_none_or(|previous| placement_cmp(*previous, candidate, &heights).is_lt())
            {
                selected.insert(node_id, candidate);
            }
        }
    }
    let mut steps = 0;
    for start in selected.keys().copied() {
        let mut cursor = Some(start);
        let mut seen = BTreeSet::new();
        while let Some(node_id) = cursor.filter(|node_id| values.contains(node_id)) {
            steps += 1;
            limits.enforce_number("treeCycleStepsPerDelivery", steps)?;
            if !seen.insert(node_id) {
                break;
            }
            cursor = selected
                .get(node_id)
                .and_then(|placement| placement.parent_node_id);
        }
    }
    Ok(())
}

fn identity_conflict() -> DeliveryOutcome {
    DeliveryOutcome::Rejected {
        code: RejectionCode::IdentityConflict,
    }
}
