//! Admission: whether a delivered group may join the field at all.
//!
//! Delivery judges what a group says about itself — its shape, its context, its own containers —
//! before it waits on anything. Promotion judges each operation against its author's view,
//! immediately before that operation folds, so a later ordinal sees what the group already wrote.
//! A verdict is a function of the group and its causal past only, which is what makes every
//! replica refuse the same groups whatever order they arrive in.

use std::{
    collections::{HashMap, HashSet},
    fmt,
};

use super::{
    collect_value_containers, implied_kind, ContainerKind, Engine, Group, OpRef, Operation,
};
use crate::protocol::CanonicalValue;

/// Why an append was refused: a law a group broke, a frame no decoder reads, or bytes the
/// application did not authorize. One vocabulary, so every ingest path and every settlement spells
/// a refusal the same way.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    ActorChain,
    ActorMismatch,
    ContainerKindMismatch,
    ContextMismatch,
    CrossActorVisibility,
    CrossContainerReference,
    DeclaredLengthMismatch,
    DependencyCycle,
    DuplicateIdentity,
    EmptyGroup,
    ForeignEpoch,
    /// A group authored for another field: an actor writes one field, so its groups belong there.
    ForeignField,
    IntentMismatch,
    InvalidTextMarkRange,
    InvalidUtf8,
    LimitExceeded,
    MemberSchemaMismatch,
    MixedVisibilityGroup,
    NonCanonical,
    NoncausalReference,
    OwnerNotUnique,
    OwnershipCycle,
    ReferenceKindMismatch,
    RequirementNotHeld,
    ScalarOffsetOverflow,
    ScalarOutOfRange,
    SelfDependency,
    StructuralIdentityNotLive,
    TargetNotLive,
    TrailingBytes,
    Truncated,
    Unadmitted,
    UnknownDependency,
    UnknownReference,
    UnknownTag,
    ZeroActor,
}

impl Refusal {
    const ALL: [Self; 36] = [
        Self::ActorChain,
        Self::ActorMismatch,
        Self::ContainerKindMismatch,
        Self::ContextMismatch,
        Self::CrossActorVisibility,
        Self::CrossContainerReference,
        Self::DeclaredLengthMismatch,
        Self::DependencyCycle,
        Self::DuplicateIdentity,
        Self::EmptyGroup,
        Self::ForeignEpoch,
        Self::ForeignField,
        Self::IntentMismatch,
        Self::InvalidTextMarkRange,
        Self::InvalidUtf8,
        Self::LimitExceeded,
        Self::MemberSchemaMismatch,
        Self::MixedVisibilityGroup,
        Self::NonCanonical,
        Self::NoncausalReference,
        Self::OwnerNotUnique,
        Self::OwnershipCycle,
        Self::ReferenceKindMismatch,
        Self::RequirementNotHeld,
        Self::ScalarOffsetOverflow,
        Self::ScalarOutOfRange,
        Self::SelfDependency,
        Self::StructuralIdentityNotLive,
        Self::TargetNotLive,
        Self::TrailingBytes,
        Self::Truncated,
        Self::Unadmitted,
        Self::UnknownDependency,
        Self::UnknownReference,
        Self::UnknownTag,
        Self::ZeroActor,
    ];

    /// The refusal a peer spelled as `code`, or `None` for a code no admitting path uses.
    #[must_use]
    pub fn decode(code: &str) -> Option<Self> {
        Self::ALL.into_iter().find(|refusal| refusal.code() == code)
    }

    /// The code the protocol corpus and every other admitting path spell this refusal with.
    #[must_use]
    pub const fn code(self) -> &'static str {
        match self {
            Self::ActorChain => "actorChain",
            Self::ActorMismatch => "actorMismatch",
            Self::ContainerKindMismatch => "containerKindMismatch",
            Self::ContextMismatch => "contextMismatch",
            Self::CrossActorVisibility => "crossActorVisibility",
            Self::CrossContainerReference => "crossContainerReference",
            Self::DeclaredLengthMismatch => "declaredLengthMismatch",
            Self::DependencyCycle => "dependencyCycle",
            Self::DuplicateIdentity => "duplicateIdentity",
            Self::EmptyGroup => "emptyGroup",
            Self::ForeignEpoch => "foreignEpoch",
            Self::ForeignField => "foreignField",
            Self::IntentMismatch => "intentMismatch",
            Self::InvalidTextMarkRange => "invalidTextMarkRange",
            Self::InvalidUtf8 => "invalidUtf8",
            Self::LimitExceeded => "limitExceeded",
            Self::MemberSchemaMismatch => "memberSchemaMismatch",
            Self::MixedVisibilityGroup => "mixedVisibilityGroup",
            Self::NonCanonical => "nonCanonical",
            Self::NoncausalReference => "noncausalReference",
            Self::OwnerNotUnique => "ownerNotUnique",
            Self::OwnershipCycle => "ownershipCycle",
            Self::ReferenceKindMismatch => "referenceKindMismatch",
            Self::RequirementNotHeld => "requirementNotHeld",
            Self::ScalarOffsetOverflow => "scalarOffsetOverflow",
            Self::ScalarOutOfRange => "scalarOutOfRange",
            Self::SelfDependency => "selfDependency",
            Self::StructuralIdentityNotLive => "structuralIdentityNotLive",
            Self::TargetNotLive => "targetNotLive",
            Self::TrailingBytes => "trailingBytes",
            Self::Truncated => "truncated",
            Self::Unadmitted => "unadmitted",
            Self::UnknownDependency => "unknownDependency",
            Self::UnknownReference => "unknownReference",
            Self::UnknownTag => "unknownTag",
            Self::ZeroActor => "zeroActor",
        }
    }
}

impl fmt::Display for Refusal {
    fn fmt(&self, formatter: &mut fmt::Formatter<'_>) -> fmt::Result {
        formatter.write_str(self.code())
    }
}

impl std::error::Error for Refusal {}

impl Engine {
    /// Why this engine refused `group_id`, if it did.
    #[must_use]
    pub fn refusal(&self, group_id: &str) -> Option<Refusal> {
        self.refused.get(group_id).copied()
    }

    /// The laws a group's own context proves before it waits on anything: it names no group its
    /// update carries later, not itself, and it stands on its actor's previous group.
    ///
    /// Only a group committed on the wire is judged: its identities are the operations that
    /// created them, which is what admission resolves. A group in the readable model's notation
    /// names containers and elements freely and is the oracle's to check.
    #[cfg_attr(
        not(any(test, feature = "testkit")),
        expect(
            clippy::unused_self,
            reason = "only the testkit examined counter reads self"
        )
    )]
    pub(super) fn judge_delivery(
        &self,
        group: &Group,
        later: super::Later<'_>,
    ) -> Result<(), Refusal> {
        #[cfg(any(test, feature = "testkit"))]
        self.examined.set(self.examined.get() + 1);
        if group.context_root.is_none() {
            return Ok(());
        }
        let named: Vec<([u8; 16], u64)> =
            super::context::ContextClock::named(&group.witness).collect();
        if named.iter().any(|(actor, counter)| {
            later.contains(&format!("{}:{counter}", crate::bytes::hex(actor)))
        }) {
            return Err(Refusal::DependencyCycle);
        }
        let Some((actor, counter)) =
            super::fold::actor_bytes(&group.actor_id).zip(group.counter.parse::<u64>().ok())
        else {
            return Ok(());
        };
        // Judged on the frame alone, never on what the field holds, so the code is the same
        // whatever order the context's other groups arrive in. A witness that leaves the own
        // actor to its base is judged by the same law once the base resolves.
        let own = named
            .iter()
            .filter(|(named, _)| *named == actor)
            .map(|(_, counter)| *counter)
            .max();
        if own.is_some_and(|own| own >= counter) {
            return Err(Refusal::SelfDependency);
        }
        // Counters start at 0 per actor, and each group stands on its actor's previous one: a
        // missing predecessor is waited on like any other named group.
        if counter > 0 && own.is_some_and(|own| own != counter - 1) {
            return Err(Refusal::ActorChain);
        }
        if let [Operation::GroupVisibilityAssign { group_id, .. }] = group.operations.as_slice() {
            if later.contains(group_id) {
                return Err(Refusal::NoncausalReference);
            }
        }
        Ok(())
    }

    /// Whether every requirement holds on this field as it stands, as
    /// `packages/embedded/src/component/merge/engine.ts` judges a push, so device and host share
    /// one law. A point slot is held by exactly the named operation, or by none when it must be
    /// empty: a cell or key by its winning assignment, a set member by its live adds, an element or
    /// node by the placement that positions it. A range holds when its visible members between the
    /// two stable gaps are exactly the listed ones, in order; a gap whose anchor is not a
    /// placement or scalar of the container, or gaps out of order, hold nothing. A slot in a
    /// container that is not active, or not of the kind the selector reads, holds nothing it could
    /// name.
    ///
    /// A device asks this of its own group before landing it, so a stale requirement lands nothing
    /// and is refused early.
    pub fn require(&self, requirements: &[crate::Requirement]) -> Result<(), Refusal> {
        let held = |requirement: &crate::Requirement| {
            let state = self
                .active
                .contains(&requirement.container)
                .then(|| self.slots.get(&requirement.container))
                .flatten()
                .map(|slot| &slot.out)?;
            let holders = match (&requirement.slot, state) {
                (crate::Slot::Cell, super::KindState::Cell(cell)) => cell
                    .entry()
                    .map(|entry| entry.operation_id)
                    .into_iter()
                    .collect(),
                (crate::Slot::Map(key), super::KindState::Map(map)) => map
                    .entry(key)
                    .map(|entry| entry.operation_id)
                    .into_iter()
                    .collect(),
                (crate::Slot::Set(member), super::KindState::Set(set)) => {
                    set.holders(member).into_iter().map(str::to_owned).collect()
                }
                (crate::Slot::Element(element), super::KindState::Sequence(sequence)) => sequence
                    .entry(element)
                    .map(|entry| entry.position_id)
                    .into_iter()
                    .collect(),
                (crate::Slot::Node(node), super::KindState::Tree(tree)) => {
                    crate::author::parse_operation_text(node)
                        .ok()
                        .and_then(|raw| crate::OperationId::decode(&raw).ok())
                        .map(crate::NodeId::from_operation)
                        .and_then(|id| tree.view().get(&id))
                        .filter(|entry| entry.node_id == *node)
                        .map(|entry| entry.position_id.clone())
                        .into_iter()
                        .collect()
                }
                (
                    crate::Slot::Range {
                        text: false,
                        from,
                        to,
                    },
                    super::KindState::Sequence(sequence),
                ) => {
                    let (start, end) = span(sequence.length(), from, to, |anchor, affinity| {
                        sequence.position_index(anchor, affinity)
                    })?;
                    if end - start != requirement.members.len() {
                        return Some(false);
                    }
                    let (_, entries) = sequence.page(start, end - start);
                    return Some(
                        entries
                            .into_iter()
                            .map(|entry| entry.position_id)
                            .eq(requirement.members.iter().cloned()),
                    );
                }
                (
                    crate::Slot::Range {
                        text: true,
                        from,
                        to,
                    },
                    super::KindState::Text(text),
                ) => {
                    let (start, end) = span(text.length(), from, to, |anchor, affinity| {
                        text.position_index(anchor, affinity)
                    })?;
                    if end - start != requirement.members.len() {
                        return Some(false);
                    }
                    let scalars: Option<Vec<String>> = (start..end)
                        .map(|index| text.scalar_at(index).map(|scalar| scalar.scalar_id))
                        .collect();
                    return Some(scalars? == requirement.members);
                }
                _ => return None,
            };
            let holders: Vec<String> = holders;
            Some(match &requirement.operation {
                None => holders.is_empty(),
                Some(operation) => holders.contains(operation),
            })
        };
        if requirements
            .iter()
            .all(|requirement| held(requirement) == Some(true))
        {
            Ok(())
        } else {
            Err(Refusal::RequirementNotHeld)
        }
    }

    /// Every law a group must meet against its author's view, judged before any of it folds.
    pub(super) fn judge_group(
        &self,
        record: &std::sync::Arc<super::GroupRecord>,
    ) -> Result<(), Refusal> {
        let controls = record
            .operations
            .iter()
            .filter(|operation| matches!(operation, Operation::GroupVisibilityAssign { .. }))
            .count();
        if controls > 0 {
            if controls != 1 || record.operations.len() != 1 {
                return Err(Refusal::MixedVisibilityGroup);
            }
            return self.judge_control(&OpRef {
                group: std::sync::Arc::clone(record),
                ordinal: 0,
            });
        }
        for ordinal in 0..record.operations.len() {
            self.judge_operation(&OpRef {
                group: std::sync::Arc::clone(record),
                ordinal,
            })?;
        }
        owners(&record.operations)?;
        if self.nesting(&record.operations).exceeds {
            return Err(Refusal::LimitExceeded);
        }
        Ok(())
    }

    /// How a group nests the field's value, read the way a row verifies it: the render depth of
    /// each container it creates and publishes, and whether anything it writes would nest past
    /// `FIELD_DEPTH`. A container is published exactly once, in its creating group, so its depth is
    /// where that reference sits and a later group reads it from the create's record alone.
    /// `packages/embedded/src/component/merge/depth.ts` is the same law.
    pub(super) fn nesting(&self, operations: &[Operation]) -> Nesting {
        let own: HashMap<&str, &Operation> = operations
            .iter()
            .map(|operation| (operation.id(), operation))
            .collect();
        let mut publications: HashMap<&str, (&Operation, usize)> = HashMap::new();
        for operation in operations {
            if let Some(value) = published_value(operation) {
                reference_offsets(value, 0, &mut |container, offset| {
                    publications.entry(container).or_insert((operation, offset));
                });
            }
        }
        let mut nesting = Nesting::default();
        for operation in operations {
            if let Operation::ContainerCreate { id, .. } = operation {
                self.create_depth(
                    id,
                    &own,
                    &publications,
                    &mut nesting.creates,
                    &mut HashSet::new(),
                );
            }
        }
        for operation in operations {
            let (Some(value), Some(container)) =
                (published_value(operation), operation.container_id())
            else {
                continue;
            };
            let at = self
                .container_depth(container, &own, &publications, &mut nesting.creates)
                .and_then(|depth| item_depth(operation, depth));
            match at {
                Some(at) => nesting.exceeds |= exceeds(value, at),
                None => nesting.unknown = true,
            }
        }
        nesting
    }

    fn container_depth(
        &self,
        container: &str,
        own: &HashMap<&str, &Operation>,
        publications: &HashMap<&str, (&Operation, usize)>,
        creates: &mut HashMap<String, usize>,
    ) -> Option<usize> {
        if self.root_kinds.contains_key(container) {
            return Some(1);
        }
        if matches!(own.get(container), Some(Operation::ContainerCreate { .. })) {
            return self.create_depth(container, own, publications, creates, &mut HashSet::new());
        }
        self.creates.get(container).and_then(|record| record.depth)
    }

    fn create_depth(
        &self,
        container: &str,
        own: &HashMap<&str, &Operation>,
        publications: &HashMap<&str, (&Operation, usize)>,
        creates: &mut HashMap<String, usize>,
        resolving: &mut HashSet<String>,
    ) -> Option<usize> {
        if let Some(depth) = creates.get(container) {
            return Some(*depth);
        }
        let (publisher, offset) = publications.get(container)?;
        if !resolving.insert(container.to_owned()) {
            return None;
        }
        let owner = publisher.container_id()?;
        let base = if self.root_kinds.contains_key(owner) {
            Some(1)
        } else if matches!(own.get(owner), Some(Operation::ContainerCreate { .. })) {
            self.create_depth(owner, own, publications, creates, resolving)
        } else {
            self.creates.get(owner).and_then(|record| record.depth)
        };
        let depth = item_depth(publisher, base?)? + offset;
        creates.insert(container.to_owned(), depth);
        Some(depth)
    }

    /// A visibility control names an ordinary group its own actor authored and its author knew.
    fn judge_control(&self, source: &OpRef) -> Result<(), Refusal> {
        let Operation::GroupVisibilityAssign { group_id, .. } = source.operation() else {
            return Ok(());
        };
        let operations = match (self.reachable.get(group_id), self.withheld.get(group_id)) {
            (Some(target), _) => &target.operations,
            (None, Some(target)) => &target.operations,
            (None, None) => return Err(Refusal::UnknownReference),
        };
        if operations
            .iter()
            .any(|operation| matches!(operation, Operation::GroupVisibilityAssign { .. }))
        {
            return Err(Refusal::ReferenceKindMismatch);
        }
        let Some(target) = self.reachable.get(group_id) else {
            return Err(Refusal::NoncausalReference);
        };
        if target.actor != source.group.actor {
            return Err(Refusal::CrossActorVisibility);
        }
        if source.group.knows(target) {
            Ok(())
        } else {
            Err(Refusal::NoncausalReference)
        }
    }

    /// One operation against its author's view: the folded state and its own group's earlier
    /// ordinals.
    fn judge_operation(&self, source: &OpRef) -> Result<(), Refusal> {
        let operation = source.operation();
        if let (Some(container), Some(kind)) = (operation.container_id(), needed_kind(operation)) {
            self.judge_target(source, container, kind)?;
        }
        if let Some(value) = published_value(operation) {
            let mut containers = Vec::new();
            collect_value_containers(value, &mut containers);
            for container in containers {
                self.judge_publication(source, &container)?;
            }
        }
        match operation {
            Operation::SequenceInsert {
                after_position_id, ..
            } => self.judge_sequence_anchor(source, after_position_id.as_deref()),
            Operation::SequenceMove {
                element_id,
                after_position_id,
                ..
            } => {
                self.within(source, element_id, Accepts::Element, false)?;
                self.judge_sequence_anchor(source, after_position_id.as_deref())
            }
            Operation::SequenceRetract { element_id, .. } => self
                .within(source, element_id, Accepts::Element, false)
                .map(drop),
            Operation::TreeInsert {
                parent_node_id,
                after_position_id,
                ..
            } => self.judge_tree_placement(
                source,
                parent_node_id.as_deref(),
                after_position_id.as_deref(),
            ),
            Operation::TreeMove {
                node_id,
                parent_node_id,
                after_position_id,
                ..
            } => {
                self.within(source, node_id, Accepts::Node, false)?;
                self.judge_tree_placement(
                    source,
                    parent_node_id.as_deref(),
                    after_position_id.as_deref(),
                )
            }
            Operation::TreeRetract { node_id, .. } => {
                self.within(source, node_id, Accepts::Node, false).map(drop)
            }
            Operation::TextInsert {
                after_scalar_id, ..
            } => after_scalar_id
                .iter()
                .try_for_each(|scalar| self.judge_scalar(source, scalar, true)),
            Operation::TextRetract { scalar_ids, .. }
            | Operation::TextMarkAssign { scalar_ids, .. }
            | Operation::TextMarkRetract { scalar_ids, .. } => scalar_ids
                .iter()
                .try_for_each(|scalar| self.judge_scalar(source, scalar, false)),
            _ => Ok(()),
        }
    }

    /// The operation `id` names as `source`'s author could name it. A name nothing held carries is
    /// unknown — or, for an anchor, a place the author could not have seen; a held operation of the
    /// wrong kind is a mismatch before it is anything else; and a held one outside the author's
    /// view is noncausal.
    fn site<'a>(
        &'a self,
        source: &'a OpRef,
        id: &str,
        accepts: Accepts,
        anchor: bool,
    ) -> Result<&'a Operation, Refusal> {
        let (group, ordinal) = id
            .rsplit_once(':')
            .and_then(|(group, ordinal)| Some((group, ordinal.parse::<usize>().ok()?)))
            .unwrap_or((id, usize::MAX));
        let (operation, causal) = if group == source.group.id.as_ref() {
            (
                source.group.operations.get(ordinal),
                ordinal < source.ordinal,
            )
        } else if let Some(record) = self.reachable.get(group) {
            (record.operations.get(ordinal), source.group.knows(record))
        } else {
            (
                self.withheld
                    .get(group)
                    .and_then(|withheld| withheld.operations.get(ordinal)),
                false,
            )
        };
        let operation = operation.ok_or(if anchor {
            Refusal::NoncausalReference
        } else {
            Refusal::UnknownReference
        })?;
        if !accepts.admits(operation) {
            return Err(Refusal::ReferenceKindMismatch);
        }
        if causal {
            Ok(operation)
        } else {
            Err(Refusal::NoncausalReference)
        }
    }

    /// A site in the same container as `source`.
    fn within<'a>(
        &'a self,
        source: &'a OpRef,
        id: &str,
        accepts: Accepts,
        anchor: bool,
    ) -> Result<&'a Operation, Refusal> {
        let site = self.site(source, id, accepts, anchor)?;
        if site.container_id().is_some() && site.container_id() == source.operation().container_id()
        {
            Ok(site)
        } else {
            Err(Refusal::CrossContainerReference)
        }
    }

    /// The container an operation writes into: the root, or a container its author knew of this
    /// kind. Whether that container still renders is rendering's to decide — an edit to a
    /// container its author saw replaced is held inert, exactly as one to a container replaced
    /// concurrently.
    fn judge_target(
        &self,
        source: &OpRef,
        container: &str,
        kind: ContainerKind,
    ) -> Result<(), Refusal> {
        if let Some(root) = self.root_kinds.get(container) {
            return (*root == kind)
                .then_some(())
                .ok_or(Refusal::ContainerKindMismatch);
        }
        let Operation::ContainerCreate { kind: created, .. } =
            self.site(source, container, Accepts::Create, false)?
        else {
            return Err(Refusal::ReferenceKindMismatch);
        };
        if *created == kind {
            Ok(())
        } else {
            Err(Refusal::ContainerKindMismatch)
        }
    }

    /// A dynamic container is published exactly once, by the group that creates it. The wire carries
    /// a reference without its kind, and the decoder takes it from that create, so a published kind
    /// cannot disagree with the created one.
    fn judge_publication(&self, source: &OpRef, container: &str) -> Result<(), Refusal> {
        let Operation::ContainerCreate { .. } =
            self.site(source, container, Accepts::Create, false)?
        else {
            return Err(Refusal::ReferenceKindMismatch);
        };
        if !same_group(source, container) {
            return Err(Refusal::OwnerNotUnique);
        }
        Ok(())
    }

    fn judge_sequence_anchor(&self, source: &OpRef, anchor: Option<&str>) -> Result<(), Refusal> {
        anchor.map_or(Ok(()), |anchor| {
            self.within(source, anchor, Accepts::SequencePlacement, true)
                .map(drop)
        })
    }

    /// A tree placement: a parent node of this tree, and an anchor placed under that same parent.
    fn judge_tree_placement(
        &self,
        source: &OpRef,
        parent: Option<&str>,
        anchor: Option<&str>,
    ) -> Result<(), Refusal> {
        if let Some(parent) = parent {
            self.within(source, parent, Accepts::Node, false)?;
        }
        let Some(anchor) = anchor else {
            return Ok(());
        };
        let anchor_parent = match self.within(source, anchor, Accepts::TreePlacement, true)? {
            Operation::TreeInsert { parent_node_id, .. }
            | Operation::TreeMove { parent_node_id, .. } => parent_node_id.as_deref(),
            _ => None,
        };
        if anchor_parent == parent {
            Ok(())
        } else {
            Err(Refusal::CrossContainerReference)
        }
    }

    /// A scalar: an offset inside one insertion of this text.
    fn judge_scalar(&self, source: &OpRef, scalar: &str, anchor: bool) -> Result<(), Refusal> {
        let (insert, offset) = scalar.rsplit_once('/').unwrap_or((scalar, ""));
        let Operation::TextInsert { text, .. } =
            self.within(source, insert, Accepts::TextInsert, anchor)?
        else {
            return Err(Refusal::ReferenceKindMismatch);
        };
        match offset.parse::<usize>() {
            Ok(offset) if offset < text.chars().count() => Ok(()),
            _ => Err(Refusal::ScalarOutOfRange),
        }
    }
}

/// What a reference in one role may name.
#[derive(Clone, Copy)]
enum Accepts {
    Create,
    Element,
    Node,
    SequencePlacement,
    TreePlacement,
    TextInsert,
}

impl Accepts {
    const fn admits(self, operation: &Operation) -> bool {
        matches!(
            (self, operation),
            (Self::Create, Operation::ContainerCreate { .. })
                | (
                    Self::Element | Self::SequencePlacement,
                    Operation::SequenceInsert { .. }
                )
                | (Self::SequencePlacement, Operation::SequenceMove { .. })
                | (
                    Self::Node | Self::TreePlacement,
                    Operation::TreeInsert { .. }
                )
                | (Self::TreePlacement, Operation::TreeMove { .. })
                | (Self::TextInsert, Operation::TextInsert { .. })
        )
    }
}

/// The container kind an operation writes into.
fn needed_kind(operation: &Operation) -> Option<ContainerKind> {
    implied_kind(operation).or(match operation {
        Operation::SequenceInsert { .. }
        | Operation::SequenceMove { .. }
        | Operation::SequenceRetract { .. } => Some(ContainerKind::Sequence),
        Operation::TreeInsert { .. }
        | Operation::TreeMove { .. }
        | Operation::TreeRetract { .. } => Some(ContainerKind::Tree),
        _ => None,
    })
}

/// The deepest a field's value may nest: a row verifies as a Convex value of at most sixteen
/// levels and the field sits one level inside its row. `crates/storage/src/field/project.rs`
/// renders past it as inert.
pub(super) const FIELD_DEPTH: usize = 16;

/// How one group nests the field's value.
#[derive(Default)]
pub(super) struct Nesting {
    /// The render depth of each container the group creates and publishes.
    pub(super) creates: HashMap<String, usize>,
    /// Whether something the group writes would nest past [`FIELD_DEPTH`].
    pub(super) exceeds: bool,
    /// Whether a container it writes has no known depth.
    pub(super) unknown: bool,
}

/// The level a value written by `operation` sits at, below its container rendered at `depth`.
fn item_depth(operation: &Operation, depth: usize) -> Option<usize> {
    match operation {
        Operation::CellAssign { .. } => Some(depth),
        Operation::SetAdd { .. }
        | Operation::MapAssign { .. }
        | Operation::SequenceInsert { .. } => Some(depth + 1),
        Operation::TreeInsert { .. } => Some(depth + 2),
        _ => None,
    }
}

/// Each container reference in `value`, with how many arrays and objects enclose it.
fn reference_offsets<'a>(
    value: &'a CanonicalValue,
    offset: usize,
    visit: &mut impl FnMut(&'a str, usize),
) {
    match value {
        CanonicalValue::Container { container_id, .. } => visit(container_id, offset),
        CanonicalValue::Array { items } => {
            for item in items {
                reference_offsets(item, offset + 1, visit);
            }
        }
        CanonicalValue::Object { entries } => {
            for entry in entries {
                reference_offsets(&entry.value, offset + 1, visit);
            }
        }
        _ => {}
    }
}

/// Whether `value`, written at level `at`, puts an array, an object, or a nesting container past
/// [`FIELD_DEPTH`].
fn exceeds(value: &CanonicalValue, at: usize) -> bool {
    match value {
        CanonicalValue::Container { kind, .. } => {
            at > FIELD_DEPTH
                && matches!(
                    kind,
                    ContainerKind::Map
                        | ContainerKind::Set
                        | ContainerKind::Sequence
                        | ContainerKind::Tree
                )
        }
        CanonicalValue::Array { items } => {
            at > FIELD_DEPTH || items.iter().any(|item| exceeds(item, at + 1))
        }
        CanonicalValue::Object { entries } => {
            at > FIELD_DEPTH || entries.iter().any(|entry| exceeds(&entry.value, at + 1))
        }
        _ => false,
    }
}

/// The value an operation publishes, for the operations that may own a container.
fn published_value(operation: &Operation) -> Option<&CanonicalValue> {
    match operation {
        Operation::CellAssign { value, .. }
        | Operation::SetAdd { value, .. }
        | Operation::MapAssign { value, .. }
        | Operation::SequenceInsert { value, .. }
        | Operation::TreeInsert { value, .. } => Some(value),
        _ => None,
    }
}

fn same_group(source: &OpRef, id: &str) -> bool {
    id.rsplit_once(':')
        .is_some_and(|(group, _)| group == source.group.id.as_ref())
}

/// Every container a group creates is owned by exactly one of its own publications, and no chain
/// of owners returns to where it started.
fn owners(operations: &[Operation]) -> Result<(), Refusal> {
    let by_id: HashMap<&str, &Operation> = operations
        .iter()
        .map(|operation| (operation.id(), operation))
        .collect();
    let creates: HashMap<&str, &str> = operations
        .iter()
        .filter_map(|operation| match operation {
            Operation::ContainerCreate { id, owner, .. } => {
                Some((id.as_str(), owner.operation_id.as_str()))
            }
            _ => None,
        })
        .collect();
    for (create, owner) in &creates {
        if owner == create {
            return Err(Refusal::OwnerNotUnique);
        }
        let mut cursor = *create;
        let mut seen = HashSet::new();
        while let Some(owner) = creates.get(cursor) {
            if !seen.insert(cursor) {
                return Err(Refusal::OwnershipCycle);
            }
            let Some(container) = by_id
                .get(owner)
                .and_then(|operation| operation.container_id())
            else {
                break;
            };
            cursor = container;
        }
    }
    Ok(())
}

/// The visible indexes a range's two gaps bound, or `None` when either names no gap of the
/// container or they are out of order.
fn span(
    length: usize,
    from: &crate::wire::Boundary,
    to: &crate::wire::Boundary,
    index: impl Fn(&str, crate::token::PositionAffinity) -> Option<usize>,
) -> Option<(usize, usize)> {
    let cut = |boundary: &crate::wire::Boundary| match &boundary.anchor {
        None => Some(if boundary.left { 0 } else { length }),
        Some(anchor) => index(
            anchor,
            if boundary.left {
                crate::token::PositionAffinity::Left
            } else {
                crate::token::PositionAffinity::Right
            },
        ),
    };
    let (start, end) = (cut(from)?, cut(to)?);
    (start <= end).then_some((start, end))
}
