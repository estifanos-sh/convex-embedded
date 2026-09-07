use std::{
    collections::{BTreeMap, BTreeSet, HashMap, HashSet},
    fmt,
};

use crate::protocol::{Container, Group, Operation, Scenario, TransitionAttempt};
use serde::{Deserialize, Serialize};
use serde_json::Value;

use crate::{codec_reference, semantic_reference};
use convex_crdt as reference;

const FORMAT: &str = "convex-crdt-maintenance-transition/v1";

#[derive(Clone, Debug, Eq, PartialEq)]
pub(crate) struct MaintenanceError(String);

impl MaintenanceError {
    fn new(message: impl Into<String>) -> Self {
        Self(message.into())
    }
}

impl fmt::Display for MaintenanceError {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.0)
    }
}

impl std::error::Error for MaintenanceError {}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct MaintenanceScenario {
    pub(crate) format: String,
    pub(crate) laws: Vec<String>,
    pub(crate) name: String,
    #[serde(rename = "initialEpoch")]
    pub(crate) initial_epoch: String,
    pub(crate) containers: Vec<Container>,
    pub(crate) attempts: Vec<TransitionAttempt>,
    pub(crate) steps: Vec<MaintenanceStep>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
#[serde(tag = "type", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum MaintenanceStep {
    Deliver {
        attempt: String,
        expected: MaintenanceDeliveryOutcome,
    },
    Observe {
        expected: Value,
    },
    Reopen,
    Maintain {
        command: MaintenanceCommand,
        expected: MaintenanceOutcome,
    },
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(
    tag = "kind",
    rename_all = "camelCase",
    rename_all_fields = "camelCase",
    deny_unknown_fields
)]
pub(crate) enum MaintenanceCommand {
    Checkpoint {
        id: String,
        through: Vec<String>,
    },
    ReplicaAdvance {
        replica: String,
        epoch: String,
        checkpoint: String,
        frontier: Vec<String>,
    },
    RevisionCreate {
        revision: String,
    },
    RevisionRemove {
        revision: String,
    },
    AnchorCreate {
        anchor: String,
        container_id: String,
        token: String,
        side: AnchorSide,
    },
    AnchorRemove {
        anchor: String,
    },
    Collect {
        checkpoint: String,
        through: Vec<String>,
    },
    Restore {
        revision: String,
        #[serde(rename = "nextEpoch")]
        next_epoch: String,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum AnchorSide {
    Before,
    After,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum MaintenanceRejectionCode {
    IdentityConflict,
    StaleEpoch,
    AnchorUnavailable,
    CheckpointMissing,
    FrontierUnavailable,
    FrontierRegression,
    RevisionActive,
    RevisionMissing,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum MaintenanceDeliveryOutcome {
    Applied {
        activated: Vec<String>,
    },
    Pending,
    Duplicate {
        settlement: MaintenanceSettlementKind,
        #[serde(default, skip_serializing_if = "Option::is_none")]
        code: Option<MaintenanceRejectionCode>,
    },
    Rejected {
        code: MaintenanceRejectionCode,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub(crate) enum MaintenanceSettlementKind {
    Applied,
    Rejected,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "camelCase", deny_unknown_fields)]
pub(crate) enum MaintenanceOutcome {
    Applied,
    Duplicate,
    Collected { retained: Vec<String> },
    Restored { from: String, to: String },
    Rejected { code: MaintenanceRejectionCode },
}

impl MaintenanceScenario {
    pub(crate) fn decode_json(bytes: &[u8]) -> Result<Self, MaintenanceError> {
        let scenario: Self = serde_json::from_slice(bytes)
            .map_err(|error| MaintenanceError::new(format!("invalid maintenance JSON: {error}")))?;
        scenario.validate()?;
        Ok(scenario)
    }

    fn validate(&self) -> Result<(), MaintenanceError> {
        if self.format != FORMAT
            || self.name.is_empty()
            || self.laws.is_empty()
            || !is_unsigned_decimal(&self.initial_epoch)
        {
            return Err(MaintenanceError::new(
                "maintenance metadata is not canonical",
            ));
        }
        require_unique_sorted_or_unsorted(&self.laws, false, "maintenance laws")?;
        if self.laws.iter().any(String::is_empty) {
            return Err(MaintenanceError::new("maintenance law is empty"));
        }
        if self.containers.len() != 1 {
            return Err(MaintenanceError::new(
                "maintenance containers must contain exactly one root",
            ));
        }
        let container_ids: Vec<_> = self
            .containers
            .iter()
            .map(|container_id| container_id.id.clone())
            .collect();
        require_unique_sorted_or_unsorted(&container_ids, false, "maintenance containers")?;
        if container_ids.iter().any(String::is_empty) {
            return Err(MaintenanceError::new("maintenance container id is empty"));
        }
        let attempt_ids: Vec<_> = self
            .attempts
            .iter()
            .map(|attempt| attempt.id.clone())
            .collect();
        require_unique_sorted_or_unsorted(&attempt_ids, false, "maintenance attempts")?;
        if attempt_ids.iter().any(String::is_empty) {
            return Err(MaintenanceError::new("maintenance attempt id is empty"));
        }
        for attempt in &self.attempts {
            codec_reference::encode_group(&attempt.group).map_err(|error| {
                MaintenanceError::new(format!(
                    "maintenance attempt {} is not canonical: {error:?}",
                    attempt.id
                ))
            })?;
        }
        self.validate_initial_epoch_attempts()?;
        self.validate_steps(&attempt_ids)?;
        self.validate_frontiers()
    }

    fn validate_initial_epoch_attempts(&self) -> Result<(), MaintenanceError> {
        let mut first_by_id = BTreeMap::<String, Group>::new();
        for attempt in self
            .attempts
            .iter()
            .filter(|attempt| attempt.group.epoch == self.initial_epoch)
        {
            first_by_id
                .entry(attempt.group.id.clone())
                .or_insert_with(|| attempt.group.clone());
        }
        for attempt in self
            .attempts
            .iter()
            .filter(|attempt| attempt.group.epoch == self.initial_epoch)
        {
            let mut groups = first_by_id.clone();
            groups.insert(attempt.group.id.clone(), attempt.group.clone());
            let groups: Vec<_> = groups.into_values().collect();
            semantic_reference::validate(&self.initial_epoch, &self.containers, &groups).map_err(
                |error| {
                    MaintenanceError::new(format!(
                        "invalid initial-epoch attempt {}: {}",
                        attempt.id,
                        error.code()
                    ))
                },
            )?;
        }
        Ok(())
    }

    fn validate_steps(&self, attempt_ids: &[String]) -> Result<(), MaintenanceError> {
        let attempts: HashSet<_> = attempt_ids.iter().map(String::as_str).collect();
        for step in &self.steps {
            match step {
                MaintenanceStep::Deliver { attempt, expected } => {
                    if !attempts.contains(attempt.as_str()) {
                        return Err(MaintenanceError::new(format!(
                            "maintenance step names unknown attempt {attempt}"
                        )));
                    }
                    validate_delivery_outcome(expected)?;
                }
                MaintenanceStep::Maintain { command, expected } => {
                    validate_command(command)?;
                    validate_maintenance_outcome(expected)?;
                }
                MaintenanceStep::Observe { .. } | MaintenanceStep::Reopen => {}
            }
        }
        Ok(())
    }

    fn validate_frontiers(&self) -> Result<(), MaintenanceError> {
        let mut groups = HashMap::new();
        for attempt in &self.attempts {
            groups
                .entry(attempt.group.id.as_str())
                .or_insert(&attempt.group);
        }
        validate_acyclic(&groups)?;
        for frontier in self.steps.iter().filter_map(|step| match step {
            MaintenanceStep::Maintain { command, .. } => command.frontier(),
            _ => None,
        }) {
            validate_frontier(frontier, &groups)?;
        }
        Ok(())
    }
}

impl MaintenanceCommand {
    fn frontier(&self) -> Option<&[String]> {
        match self {
            Self::Checkpoint { through, .. } | Self::Collect { through, .. } => Some(through),
            Self::ReplicaAdvance { frontier, .. } => Some(frontier),
            _ => None,
        }
    }
}

fn is_unsigned_decimal(value: &str) -> bool {
    value == "0"
        || value
            .as_bytes()
            .first()
            .is_some_and(|byte| (b'1'..=b'9').contains(byte))
            && value.as_bytes()[1..].iter().all(u8::is_ascii_digit)
}

fn is_group_id(value: &str) -> bool {
    value.rsplit_once(':').is_some_and(|(actor, counter)| {
        !actor.is_empty() && !actor.contains(':') && is_unsigned_decimal(counter)
    })
}

fn is_operation_id(value: &str) -> bool {
    value
        .rsplit_once(':')
        .is_some_and(|(group, ordinal)| is_group_id(group) && is_unsigned_decimal(ordinal))
}

fn is_anchor_token(value: &str) -> bool {
    value.rsplit_once('/').map_or_else(
        || is_operation_id(value),
        |(operation, offset)| is_operation_id(operation) && is_unsigned_decimal(offset),
    )
}

fn require_nonempty(value: &str, subject: &str) -> Result<(), MaintenanceError> {
    if value.is_empty() {
        Err(MaintenanceError::new(format!("{subject} is empty")))
    } else {
        Ok(())
    }
}

fn require_unique_sorted_or_unsorted(
    values: &[String],
    sorted: bool,
    subject: &str,
) -> Result<(), MaintenanceError> {
    let unique: HashSet<_> = values.iter().collect();
    if unique.len() != values.len() {
        return Err(MaintenanceError::new(format!(
            "{subject} must contain unique values"
        )));
    }
    if sorted && values.windows(2).any(|pair| pair[0] >= pair[1]) {
        return Err(MaintenanceError::new(format!(
            "{subject} must be sorted by UTF-8 bytes"
        )));
    }
    Ok(())
}

fn validate_frontier(
    frontier: &[String],
    groups: &HashMap<&str, &Group>,
) -> Result<(), MaintenanceError> {
    require_unique_sorted_or_unsorted(frontier, true, "maintenance frontier")?;
    for id in frontier {
        if !is_group_id(id) || !groups.contains_key(id.as_str()) {
            return Err(MaintenanceError::new(format!(
                "maintenance frontier names unknown group {id}"
            )));
        }
    }
    for (index, left) in frontier.iter().enumerate() {
        for right in &frontier[index + 1..] {
            if reaches(groups, left, right) || reaches(groups, right, left) {
                return Err(MaintenanceError::new(
                    "maintenance frontier must be a causal antichain",
                ));
            }
        }
    }
    Ok(())
}

fn reaches(groups: &HashMap<&str, &Group>, from: &str, target: &str) -> bool {
    let mut pending = vec![from];
    let mut seen = HashSet::new();
    while let Some(id) = pending.pop() {
        if id == target {
            return true;
        }
        if seen.insert(id) {
            if let Some(group) = groups.get(id) {
                pending.extend(group.dependency_group_ids.iter().map(String::as_str));
            }
        }
    }
    false
}

fn validate_acyclic(groups: &HashMap<&str, &Group>) -> Result<(), MaintenanceError> {
    let mut finished = HashSet::new();
    for start in groups.keys().copied() {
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
                return Err(MaintenanceError::new(
                    "maintenance groups contain a causal cycle",
                ));
            }
            stack.push((id, true));
            if let Some(group) = groups.get(id) {
                stack.extend(
                    group
                        .dependency_group_ids
                        .iter()
                        .filter(|dependency| groups.contains_key(dependency.as_str()))
                        .map(|dependency| (dependency.as_str(), false)),
                );
            }
        }
    }
    Ok(())
}

fn validate_command(command: &MaintenanceCommand) -> Result<(), MaintenanceError> {
    match command {
        MaintenanceCommand::Checkpoint { id, .. } => require_nonempty(id, "checkpoint id"),
        MaintenanceCommand::ReplicaAdvance {
            replica,
            epoch,
            checkpoint,
            ..
        } => {
            require_nonempty(replica, "replica")?;
            require_nonempty(checkpoint, "checkpoint")?;
            if !is_unsigned_decimal(epoch) {
                return Err(MaintenanceError::new("replica epoch is not canonical"));
            }
            Ok(())
        }
        MaintenanceCommand::RevisionCreate { revision }
        | MaintenanceCommand::RevisionRemove { revision } => require_nonempty(revision, "revision"),
        MaintenanceCommand::AnchorCreate {
            anchor,
            container_id,
            token,
            ..
        } => {
            require_nonempty(anchor, "anchor")?;
            require_nonempty(container_id, "anchor container")?;
            if !is_anchor_token(token) {
                return Err(MaintenanceError::new("anchor token is not canonical"));
            }
            Ok(())
        }
        MaintenanceCommand::AnchorRemove { anchor } => require_nonempty(anchor, "anchor"),
        MaintenanceCommand::Collect { checkpoint, .. } => {
            require_nonempty(checkpoint, "checkpoint")
        }
        MaintenanceCommand::Restore {
            revision,
            next_epoch,
        } => {
            require_nonempty(revision, "revision")?;
            if !is_unsigned_decimal(next_epoch) {
                return Err(MaintenanceError::new("restore epoch is not canonical"));
            }
            Ok(())
        }
    }
}

fn validate_delivery_outcome(outcome: &MaintenanceDeliveryOutcome) -> Result<(), MaintenanceError> {
    match outcome {
        MaintenanceDeliveryOutcome::Applied { activated } => {
            require_unique_sorted_or_unsorted(activated, true, "activated groups")?;
            if activated.iter().any(|id| !is_group_id(id)) {
                return Err(MaintenanceError::new("activated group id is not canonical"));
            }
        }
        MaintenanceDeliveryOutcome::Duplicate { settlement, code } => match (settlement, code) {
            (MaintenanceSettlementKind::Applied, None)
            | (MaintenanceSettlementKind::Rejected, Some(_)) => {}
            _ => {
                return Err(MaintenanceError::new(
                    "duplicate settlement has an invalid code shape",
                ));
            }
        },
        MaintenanceDeliveryOutcome::Pending | MaintenanceDeliveryOutcome::Rejected { .. } => {}
    }
    Ok(())
}

fn validate_maintenance_outcome(outcome: &MaintenanceOutcome) -> Result<(), MaintenanceError> {
    if let MaintenanceOutcome::Collected { retained } = outcome {
        require_unique_sorted_or_unsorted(retained, true, "retention roots")?;
        if retained.iter().any(String::is_empty) {
            return Err(MaintenanceError::new("retention root is empty"));
        }
    }
    if let MaintenanceOutcome::Restored { from, to } = outcome {
        if !is_unsigned_decimal(from) || !is_unsigned_decimal(to) {
            return Err(MaintenanceError::new("restored epochs are not canonical"));
        }
    }
    Ok(())
}

#[derive(Clone)]
struct Pending {
    bytes: Vec<u8>,
    group: Group,
}

#[derive(Clone)]
enum Settlement {
    Applied {
        bytes: Vec<u8>,
    },
    Rejected {
        bytes: Vec<u8>,
        code: MaintenanceRejectionCode,
    },
}

impl Settlement {
    fn bytes(&self) -> &[u8] {
        match self {
            Self::Applied { bytes } | Self::Rejected { bytes, .. } => bytes,
        }
    }

    fn duplicate(&self) -> MaintenanceDeliveryOutcome {
        match self {
            Self::Applied { .. } => MaintenanceDeliveryOutcome::Duplicate {
                settlement: MaintenanceSettlementKind::Applied,
                code: None,
            },
            Self::Rejected { code, .. } => MaintenanceDeliveryOutcome::Duplicate {
                settlement: MaintenanceSettlementKind::Rejected,
                code: Some(*code),
            },
        }
    }
}

#[derive(Clone)]
struct Checkpoint {
    epoch: String,
    through: Vec<String>,
    groups: BTreeMap<String, Group>,
}

#[derive(Clone)]
struct Replica {
    epoch: String,
    checkpoint: String,
    frontier: Vec<String>,
}

#[derive(Clone)]
struct Revision {
    _epoch: String,
    frontier: Vec<String>,
    groups: BTreeMap<String, Group>,
}

#[derive(Clone)]
struct ActiveCheckpoint {
    id: String,
    epoch: String,
    frontier: Vec<String>,
}

#[derive(Clone, Eq, PartialEq)]
struct Anchor {
    container_id: String,
    token: String,
    side: AnchorSide,
}

#[derive(Clone)]
struct DurableState {
    epoch: String,
    base_groups: BTreeMap<String, Group>,
    applied: BTreeMap<String, Group>,
    pending: BTreeMap<String, Pending>,
    settlements: BTreeMap<String, Settlement>,
    checkpoints: BTreeMap<String, Checkpoint>,
    active_checkpoint: ActiveCheckpoint,
    replicas: BTreeMap<String, Replica>,
    revisions: BTreeMap<String, Revision>,
    anchors: BTreeMap<String, Anchor>,
    active_revision: Option<String>,
    origin_frontier: Vec<String>,
}

pub(crate) struct MaintenanceSubject {
    scenario: MaintenanceScenario,
    durable: DurableState,
}

impl MaintenanceSubject {
    pub(crate) fn new(scenario: MaintenanceScenario) -> Self {
        let epoch = scenario.initial_epoch.clone();
        Self {
            scenario,
            durable: DurableState {
                active_checkpoint: ActiveCheckpoint {
                    id: format!("origin:{epoch}"),
                    epoch: epoch.clone(),
                    frontier: Vec::new(),
                },
                epoch,
                base_groups: BTreeMap::new(),
                applied: BTreeMap::new(),
                pending: BTreeMap::new(),
                settlements: BTreeMap::new(),
                checkpoints: BTreeMap::new(),
                replicas: BTreeMap::new(),
                revisions: BTreeMap::new(),
                anchors: BTreeMap::new(),
                active_revision: None,
                origin_frontier: Vec::new(),
            },
        }
    }

    pub(crate) fn reopen(&self) -> Self {
        Self {
            scenario: self.scenario.clone(),
            durable: self.durable.clone(),
        }
    }

    pub(crate) fn deliver(
        &mut self,
        bytes: &[u8],
    ) -> Result<MaintenanceDeliveryOutcome, codec_reference::CodecError> {
        let group = codec_reference::decode_group(bytes)?;
        if let Some(settlement) = self.durable.settlements.get(&group.id) {
            return Ok(if settlement.bytes() == bytes {
                settlement.duplicate()
            } else {
                rejected(MaintenanceRejectionCode::IdentityConflict)
            });
        }
        if let Some(pending) = self.durable.pending.get(&group.id) {
            if pending.bytes != bytes {
                return Ok(rejected(MaintenanceRejectionCode::IdentityConflict));
            }
        }
        if group.epoch != self.durable.epoch {
            self.durable.pending.remove(&group.id);
            return Ok(self.reject(group.id, bytes, MaintenanceRejectionCode::StaleEpoch));
        }
        if !group
            .dependency_group_ids
            .iter()
            .all(|dependency| self.semantic_groups().contains_key(dependency))
        {
            self.durable.pending.insert(
                group.id.clone(),
                Pending {
                    bytes: bytes.to_vec(),
                    group,
                },
            );
            return Ok(MaintenanceDeliveryOutcome::Pending);
        }
        self.apply(group, bytes.to_vec());
        let mut activated = self.activate_pending();
        activated.sort();
        Ok(MaintenanceDeliveryOutcome::Applied { activated })
    }

    pub(crate) fn maintain(&mut self, command: &MaintenanceCommand) -> MaintenanceOutcome {
        match command {
            MaintenanceCommand::Checkpoint { id, through } => self.checkpoint(id, through),
            MaintenanceCommand::Collect {
                checkpoint,
                through,
            } => self.collect_test_only(checkpoint, through),
            MaintenanceCommand::ReplicaAdvance {
                replica,
                epoch,
                checkpoint,
                frontier,
            } => self.replica_advance(replica, epoch, checkpoint, frontier),
            MaintenanceCommand::RevisionCreate { revision } => self.revision_create(revision),
            MaintenanceCommand::RevisionRemove { revision } => self.revision_remove(revision),
            MaintenanceCommand::AnchorCreate {
                anchor,
                container_id,
                token,
                side,
            } => self.anchor_create(anchor, container_id, token, *side),
            MaintenanceCommand::AnchorRemove { anchor } => {
                if self.durable.anchors.remove(anchor).is_some() {
                    MaintenanceOutcome::Applied
                } else {
                    MaintenanceOutcome::Duplicate
                }
            }
            MaintenanceCommand::Restore {
                revision,
                next_epoch,
            } => self.restore(revision, next_epoch),
        }
    }

    pub(crate) fn observe(&self) -> Value {
        let groups: Vec<_> = self
            .semantic_groups()
            .into_values()
            .map(|mut group| {
                group.epoch.clone_from(&self.durable.epoch);
                group
            })
            .collect();
        let delivery = groups
            .iter()
            .map(|group| group.id.clone())
            .collect::<Vec<_>>();
        reference::evaluate(
            &Scenario {
                format: "convex-crdt-scenario/v1".to_owned(),
                law: self.scenario.laws[0].clone(),
                name: self.scenario.name.clone(),
                epoch: self.durable.epoch.clone(),
                containers: self.scenario.containers.clone(),
                groups,
                deliveries: Vec::new(),
                prefixes: Vec::new(),
                expected: Value::Object(serde_json::Map::new()),
            },
            &delivery,
        )
    }

    fn semantic_groups(&self) -> BTreeMap<String, Group> {
        let mut groups = BTreeMap::new();
        for (id, group) in &self.durable.base_groups {
            let mut projected = group.clone();
            projected.epoch.clone_from(&self.durable.epoch);
            groups.insert(id.clone(), projected);
        }
        for (id, group) in &self.durable.applied {
            let mut projected = group.clone();
            projected.epoch.clone_from(&self.durable.epoch);
            projected
                .dependency_group_ids
                .extend(self.durable.origin_frontier.iter().cloned());
            projected.dependency_group_ids.sort();
            projected.dependency_group_ids.dedup();
            groups.insert(id.clone(), projected);
        }
        groups
    }

    fn apply(&mut self, group: Group, bytes: Vec<u8>) {
        let id = group.id.clone();
        self.durable.applied.insert(id.clone(), group);
        self.durable
            .settlements
            .insert(id, Settlement::Applied { bytes });
    }

    fn reject(
        &mut self,
        id: String,
        bytes: &[u8],
        code: MaintenanceRejectionCode,
    ) -> MaintenanceDeliveryOutcome {
        self.durable.settlements.insert(
            id,
            Settlement::Rejected {
                bytes: bytes.to_vec(),
                code,
            },
        );
        rejected(code)
    }

    fn activate_pending(&mut self) -> Vec<String> {
        let mut activated = Vec::new();
        loop {
            let groups = self.semantic_groups();
            let eligible: Vec<_> = self
                .durable
                .pending
                .iter()
                .filter(|(_, pending)| {
                    pending.group.epoch == self.durable.epoch
                        && pending
                            .group
                            .dependency_group_ids
                            .iter()
                            .all(|dependency| groups.contains_key(dependency))
                })
                .map(|(id, _)| id.clone())
                .collect();
            if eligible.is_empty() {
                return activated;
            }
            for id in eligible {
                let Some(pending) = self.durable.pending.remove(&id) else {
                    continue;
                };
                self.apply(pending.group, pending.bytes);
                activated.push(id);
            }
        }
    }

    fn closure(&self, frontier: &[String]) -> Option<BTreeMap<String, Group>> {
        let groups = self.semantic_groups();
        let mut result = BTreeMap::new();
        let mut pending = frontier.to_vec();
        while let Some(id) = pending.pop() {
            if result.contains_key(&id) {
                continue;
            }
            let group = groups.get(&id).cloned()?;
            pending.extend(group.dependency_group_ids.iter().cloned());
            result.insert(id, group);
        }
        Some(result)
    }

    fn checkpoint(&mut self, id: &str, through: &[String]) -> MaintenanceOutcome {
        if let Some(existing) = self.durable.checkpoints.get(id) {
            return if existing.epoch == self.durable.epoch && existing.through == through {
                MaintenanceOutcome::Duplicate
            } else {
                rejected_maintenance(MaintenanceRejectionCode::IdentityConflict)
            };
        }
        let Some(groups) = self.closure(through) else {
            return rejected_maintenance(MaintenanceRejectionCode::FrontierUnavailable);
        };
        self.durable.checkpoints.insert(
            id.to_owned(),
            Checkpoint {
                epoch: self.durable.epoch.clone(),
                through: through.to_vec(),
                groups,
            },
        );
        self.durable.active_checkpoint = ActiveCheckpoint {
            id: id.to_owned(),
            epoch: self.durable.epoch.clone(),
            frontier: through.to_vec(),
        };
        MaintenanceOutcome::Applied
    }

    // Test-oracle representation only. This is not a production active-epoch GC API.
    fn collect_test_only(&mut self, checkpoint_id: &str, through: &[String]) -> MaintenanceOutcome {
        let Some(checkpoint) = self.durable.checkpoints.get(checkpoint_id).cloned() else {
            return rejected_maintenance(MaintenanceRejectionCode::CheckpointMissing);
        };
        if checkpoint.epoch != self.durable.epoch || checkpoint.through != through {
            return rejected_maintenance(MaintenanceRejectionCode::StaleEpoch);
        }
        let collected: BTreeSet<_> = checkpoint.groups.keys().cloned().collect();
        self.durable.base_groups = checkpoint.groups;
        for id in &collected {
            self.durable.applied.remove(id);
        }
        MaintenanceOutcome::Collected {
            retained: self.retention_roots(&collected),
        }
    }

    fn retention_roots(&self, collected: &BTreeSet<String>) -> Vec<String> {
        let groups = self.semantic_groups();
        let mut roots = BTreeSet::new();
        for (replica, record) in &self.durable.replicas {
            if record.epoch == self.durable.epoch
                && collected
                    .iter()
                    .any(|id| !frontier_covers(&record.frontier, id, &groups))
            {
                roots.insert(format!("replica:{replica}"));
            }
        }
        for (revision, snapshot) in &self.durable.revisions {
            if snapshot.groups.keys().any(|id| collected.contains(id)) {
                roots.insert(format!("revision:{revision}"));
            }
        }
        for (anchor, value) in &self.durable.anchors {
            if operation_group(&value.token).is_some_and(|id| collected.contains(id)) {
                roots.insert(format!("anchor:{anchor}"));
            }
        }
        for id in collected {
            let Some(group) = groups.get(id) else {
                continue;
            };
            if group
                .operations
                .iter()
                .any(|operation| matches!(operation, Operation::GroupVisibilityAssign { .. }))
            {
                continue;
            }
            roots.insert(format!("visibility:{}:{}", group.actor_id, group.counter));
        }
        for id in self.durable.pending.keys() {
            roots.insert(format!("pending:{id}"));
        }
        roots.into_iter().collect()
    }

    fn replica_advance(
        &mut self,
        replica: &str,
        epoch: &str,
        checkpoint: &str,
        frontier: &[String],
    ) -> MaintenanceOutcome {
        if epoch != self.durable.epoch {
            return rejected_maintenance(MaintenanceRejectionCode::StaleEpoch);
        }
        let groups = self.semantic_groups();
        if !self.checkpoint_available(checkpoint)
            || frontier.iter().any(|id| !groups.contains_key(id))
        {
            return rejected_maintenance(MaintenanceRejectionCode::FrontierUnavailable);
        }
        if let Some(previous) = self.durable.replicas.get(replica) {
            if previous.epoch == epoch
                && previous.checkpoint == checkpoint
                && previous.frontier == frontier
            {
                return MaintenanceOutcome::Duplicate;
            }
            if previous.epoch != epoch
                || previous
                    .frontier
                    .iter()
                    .any(|id| !frontier_covers(frontier, id, &groups))
            {
                return rejected_maintenance(MaintenanceRejectionCode::FrontierRegression);
            }
        }
        self.durable.replicas.insert(
            replica.to_owned(),
            Replica {
                epoch: epoch.to_owned(),
                checkpoint: checkpoint.to_owned(),
                frontier: frontier.to_vec(),
            },
        );
        MaintenanceOutcome::Applied
    }

    fn revision_create(&mut self, revision: &str) -> MaintenanceOutcome {
        if self.durable.revisions.contains_key(revision) {
            return MaintenanceOutcome::Duplicate;
        }
        self.durable.revisions.insert(
            revision.to_owned(),
            Revision {
                _epoch: self.durable.epoch.clone(),
                frontier: self.current_frontier(),
                groups: self.semantic_groups(),
            },
        );
        MaintenanceOutcome::Applied
    }

    fn revision_remove(&mut self, revision: &str) -> MaintenanceOutcome {
        if !self.durable.revisions.contains_key(revision) {
            return rejected_maintenance(MaintenanceRejectionCode::RevisionMissing);
        }
        if self.durable.active_revision.as_deref() == Some(revision) {
            return rejected_maintenance(MaintenanceRejectionCode::RevisionActive);
        }
        self.durable.revisions.remove(revision);
        MaintenanceOutcome::Applied
    }

    fn anchor_create(
        &mut self,
        anchor: &str,
        container_id: &str,
        token: &str,
        side: AnchorSide,
    ) -> MaintenanceOutcome {
        let available = self.anchor_token_available(container_id, token);
        if !available {
            return rejected_maintenance(MaintenanceRejectionCode::AnchorUnavailable);
        }
        let candidate = Anchor {
            container_id: container_id.to_owned(),
            token: token.to_owned(),
            side,
        };
        if let Some(existing) = self.durable.anchors.get(anchor) {
            return if existing == &candidate {
                MaintenanceOutcome::Duplicate
            } else {
                rejected_maintenance(MaintenanceRejectionCode::IdentityConflict)
            };
        }
        self.durable.anchors.insert(anchor.to_owned(), candidate);
        MaintenanceOutcome::Applied
    }

    fn restore(&mut self, revision: &str, next_epoch: &str) -> MaintenanceOutcome {
        let Some(snapshot) = self.durable.revisions.get(revision).cloned() else {
            return rejected_maintenance(MaintenanceRejectionCode::RevisionMissing);
        };
        if self.durable.active_revision.as_deref() == Some(revision)
            && next_epoch == self.durable.epoch
        {
            return MaintenanceOutcome::Duplicate;
        }
        if !compare_decimal(next_epoch, &self.durable.epoch).is_gt() {
            return rejected_maintenance(MaintenanceRejectionCode::StaleEpoch);
        }
        let from = std::mem::replace(&mut self.durable.epoch, next_epoch.to_owned());
        self.durable.base_groups = snapshot.groups;
        self.durable.applied.clear();
        self.durable.active_revision = Some(revision.to_owned());
        self.durable.origin_frontier = snapshot.frontier.clone();
        self.durable.active_checkpoint = ActiveCheckpoint {
            id: format!("revision:{revision}"),
            epoch: next_epoch.to_owned(),
            frontier: snapshot.frontier,
        };
        MaintenanceOutcome::Restored {
            from,
            to: next_epoch.to_owned(),
        }
    }

    fn checkpoint_available(&self, id: &str) -> bool {
        (self.durable.active_checkpoint.id == id
            && self.durable.active_checkpoint.epoch == self.durable.epoch
            && self
                .durable
                .active_checkpoint
                .frontier
                .iter()
                .all(|group| self.semantic_groups().contains_key(group)))
            || self
                .durable
                .checkpoints
                .get(id)
                .is_some_and(|checkpoint| checkpoint.epoch == self.durable.epoch)
    }

    fn current_frontier(&self) -> Vec<String> {
        let groups = self.semantic_groups();
        let dependency_group_ids: BTreeSet<_> = groups
            .values()
            .flat_map(|group| group.dependency_group_ids.iter().cloned())
            .collect();
        groups
            .keys()
            .filter(|id| !dependency_group_ids.contains(*id))
            .cloned()
            .collect()
    }

    fn anchor_token_available(&self, container_id: &str, token: &str) -> bool {
        let (operation_id, scalar_offset) = token
            .rsplit_once('/')
            .map_or((token, None), |(operation, offset)| {
                (operation, Some(offset))
            });
        self.semantic_groups().values().any(|group| {
            group.operations.iter().any(|operation| {
                if operation.id() != operation_id || operation.container_id() != Some(container_id)
                {
                    return false;
                }
                if let Some(offset) = scalar_offset {
                    let Operation::TextInsert { text, .. } = operation else {
                        return false;
                    };
                    return offset
                        .parse::<usize>()
                        .ok()
                        .is_some_and(|index| index < text.chars().count());
                }
                matches!(
                    operation,
                    Operation::SequenceInsert { .. }
                        | Operation::SequenceMove { .. }
                        | Operation::TreeInsert { .. }
                        | Operation::TreeMove { .. }
                )
            })
        })
    }
}

fn compare_decimal(left: &str, right: &str) -> std::cmp::Ordering {
    left.len()
        .cmp(&right.len())
        .then_with(|| left.as_bytes().cmp(right.as_bytes()))
}

fn operation_group(id: &str) -> Option<&str> {
    id.rsplit_once(':').map(|(group, _)| group)
}

fn frontier_covers(frontier: &[String], target: &str, groups: &BTreeMap<String, Group>) -> bool {
    frontier.iter().any(|start| {
        let mut pending = vec![start.as_str()];
        let mut seen = HashSet::new();
        while let Some(id) = pending.pop() {
            if id == target {
                return true;
            }
            if seen.insert(id) {
                if let Some(group) = groups.get(id) {
                    pending.extend(group.dependency_group_ids.iter().map(String::as_str));
                }
            }
        }
        false
    })
}

fn rejected(code: MaintenanceRejectionCode) -> MaintenanceDeliveryOutcome {
    MaintenanceDeliveryOutcome::Rejected { code }
}

fn rejected_maintenance(code: MaintenanceRejectionCode) -> MaintenanceOutcome {
    MaintenanceOutcome::Rejected { code }
}
