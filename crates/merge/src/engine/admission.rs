//! Admission: whether a delivered group may join the field at all.
//!
//! Delivery judges what a group says about itself — its shape, its context, its own containers —
//! before it waits on anything. Promotion judges each operation against its author's view,
//! immediately before that operation folds, so a later ordinal sees what the group already wrote.
//! A verdict is a function of the group and its causal past only, which is what makes every
//! replica refuse the same groups whatever order they arrive in.
use crate::hash::{HashMap, HashSet};

use std::fmt;

use super::{
    collect_value_containers, implied_kind, ContainerKind, Engine, Group, OpRef, Operation,
};
use crate::protocol::{Address, CanonicalValue};
use crate::{OperationId, ScalarId};

/// Why an append was refused: a law a group broke, a frame no decoder reads, or bytes the
/// application did not authorize. One vocabulary, so every ingest path and every settlement spells
/// a refusal the same way.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Refusal {
    ActorChain,
    ActorMismatch,
    ContainerKindMismatch,
    ContextMismatch,
    CrossContainerReference,
    DeclaredLengthMismatch,
    DependencyCycle,
    DuplicateIdentity,
    EmptyGroup,
    /// A group authored for another field: an actor writes one field, so its groups belong there.
    ForeignField,
    IntentMismatch,
    InvalidTextMarkRange,
    InvalidUtf8,
    LimitExceeded,
    MemberSchemaMismatch,
    NonCanonical,
    NoncausalReference,
    OwnerNotUnique,
    OwnershipCycle,
    ReferenceKindMismatch,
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
    const ALL: [Self; 32] = [
        Self::ActorChain,
        Self::ActorMismatch,
        Self::ContainerKindMismatch,
        Self::ContextMismatch,
        Self::CrossContainerReference,
        Self::DeclaredLengthMismatch,
        Self::DependencyCycle,
        Self::DuplicateIdentity,
        Self::EmptyGroup,
        Self::ForeignField,
        Self::IntentMismatch,
        Self::InvalidTextMarkRange,
        Self::InvalidUtf8,
        Self::LimitExceeded,
        Self::MemberSchemaMismatch,
        Self::NonCanonical,
        Self::NoncausalReference,
        Self::OwnerNotUnique,
        Self::OwnershipCycle,
        Self::ReferenceKindMismatch,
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
            Self::CrossContainerReference => "crossContainerReference",
            Self::DeclaredLengthMismatch => "declaredLengthMismatch",
            Self::DependencyCycle => "dependencyCycle",
            Self::DuplicateIdentity => "duplicateIdentity",
            Self::EmptyGroup => "emptyGroup",
            Self::ForeignField => "foreignField",
            Self::IntentMismatch => "intentMismatch",
            Self::InvalidTextMarkRange => "invalidTextMarkRange",
            Self::InvalidUtf8 => "invalidUtf8",
            Self::LimitExceeded => "limitExceeded",
            Self::MemberSchemaMismatch => "memberSchemaMismatch",
            Self::NonCanonical => "nonCanonical",
            Self::NoncausalReference => "noncausalReference",
            Self::OwnerNotUnique => "ownerNotUnique",
            Self::OwnershipCycle => "ownershipCycle",
            Self::ReferenceKindMismatch => "referenceKindMismatch",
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
    pub fn refusal(&self, group_id: &crate::GroupId) -> Option<Refusal> {
        self.refused.get(group_id).copied()
    }

    /// The laws a group's own context proves before it waits on anything: it names no group its
    /// update carries later, not itself, and it stands on its actor's previous group.
    pub(super) fn judge_delivery(
        group: &Group,
        (actor, counter): ([u8; 16], u64),
        later: super::Later<'_>,
    ) -> Result<(), Refusal> {
        let named: Vec<([u8; 16], u64)> =
            super::context::ContextClock::named(&group.witness).collect();
        if named
            .iter()
            .any(|(actor, counter)| later.contains(actor, *counter))
        {
            return Err(Refusal::DependencyCycle);
        }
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
        Ok(())
    }

    /// Every law a group must meet against its author's view, judged before any of it folds;
    /// `nesting` is how the group nests the field's value.
    pub(super) fn judge_group(
        &self,
        record: &std::sync::Arc<super::GroupRecord>,
        nesting: &Nesting,
    ) -> Result<(), Refusal> {
        for ordinal in 0..record.operations.len() {
            self.judge_operation(&OpRef {
                group: std::sync::Arc::clone(record),
                ordinal,
            })?;
        }
        owners(&record.operations)?;
        if nesting.exceeds {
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
        let mut publications: HashMap<OperationId, (&Operation, usize)> = HashMap::default();
        for operation in operations {
            if let Some(value) = published_value(operation) {
                reference_offsets(value, 0, &mut |container, offset| {
                    publications.entry(container).or_insert((operation, offset));
                });
            }
        }
        let own = Own {
            operations,
            publications: &publications,
        };
        let mut nesting = Nesting::default();
        for operation in operations {
            if let Operation::ContainerCreate { id, .. } = operation {
                self.create_depth(*id, &own, &mut nesting.creates, &mut HashSet::default());
            }
        }
        for operation in operations {
            let (Some(value), Some(container)) =
                (published_value(operation), operation.container_id())
            else {
                continue;
            };
            let at = self
                .container_depth(container, &own, &mut nesting.creates)
                .and_then(|depth| item_depth(operation, depth));
            // Every container an admitted group writes has a create record holding its depth, so
            // the engine, which holds them all, always knows where a write lands.
            if let Some(at) = at {
                nesting.exceeds |= exceeds(value, at);
            }
        }
        nesting
    }
    fn container_depth(
        &self,
        container: Address,
        own: &Own<'_>,
        creates: &mut HashMap<OperationId, usize>,
    ) -> Option<usize> {
        let Address::Created(container) = container else {
            return Some(1);
        };
        if own.creates(container) {
            return self.create_depth(container, own, creates, &mut HashSet::default());
        }
        self.creates.get(&container).and_then(|record| record.depth)
    }
    fn create_depth(
        &self,
        container: OperationId,
        own: &Own<'_>,
        creates: &mut HashMap<OperationId, usize>,
        resolving: &mut HashSet<OperationId>,
    ) -> Option<usize> {
        if let Some(depth) = creates.get(&container) {
            return Some(*depth);
        }
        let (publisher, offset) = own.publications.get(&container)?;
        if !resolving.insert(container) {
            return None;
        }
        let base = match publisher.container_id()? {
            Address::Root => Some(1),
            Address::Created(owner) if own.creates(owner) => {
                self.create_depth(owner, own, creates, resolving)
            }
            Address::Created(owner) => self.creates.get(&owner).and_then(|record| record.depth),
        };
        let depth = item_depth(publisher, base?)? + offset;
        creates.insert(container, depth);
        Some(depth)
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
                self.judge_publication(source, container)?;
            }
        }
        match operation {
            Operation::SequenceInsert {
                after_position_id, ..
            } => self.judge_sequence_anchor(source, *after_position_id),
            Operation::SequenceMove {
                element_id,
                after_position_id,
                ..
            } => {
                self.within(source, *element_id, Accepts::Element, false)?;
                self.judge_sequence_anchor(source, *after_position_id)
            }
            Operation::SequenceRetract { element_id, .. } => self
                .within(source, *element_id, Accepts::Element, false)
                .map(drop),
            Operation::TreeInsert {
                parent_node_id,
                after_position_id,
                ..
            } => self.judge_tree_placement(source, *parent_node_id, *after_position_id),
            Operation::TreeMove {
                node_id,
                parent_node_id,
                after_position_id,
                ..
            } => {
                self.within(source, *node_id, Accepts::Node, false)?;
                self.judge_tree_placement(source, *parent_node_id, *after_position_id)
            }
            Operation::TreeRetract { node_id, .. } => self
                .within(source, *node_id, Accepts::Node, false)
                .map(drop),
            Operation::TextInsert {
                after_scalar_id, ..
            } => after_scalar_id.iter().try_for_each(|scalar| {
                within_insert(
                    scalar,
                    self.insert_length(source, scalar.operation_id, true)?,
                )
            }),
            Operation::TextRetract { scalars, .. }
            | Operation::TextMarkAssign { scalars, .. }
            | Operation::TextMarkRetract { scalars, .. } => {
                // The wire lists one insertion's runs together, so each insertion is judged once,
                // and a run is in range exactly when its last scalar is.
                let mut judged: Option<(OperationId, usize)> = None;
                for run in scalars {
                    let insert = run.operation_id;
                    let length = match judged {
                        Some((held, length)) if held == insert => length,
                        _ => {
                            let length = self.insert_length(source, insert, false)?;
                            judged = Some((insert, length));
                            length
                        }
                    };
                    within_insert(
                        &ScalarId {
                            operation_id: insert,
                            scalar_offset: run.last,
                        },
                        length,
                    )?;
                }
                Ok(())
            }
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
        id: OperationId,
        accepts: Accepts,
        anchor: bool,
    ) -> Result<&'a Operation, Refusal> {
        let unknown = || {
            Err(if anchor {
                Refusal::NoncausalReference
            } else {
                Refusal::UnknownReference
            })
        };
        let (group, ordinal) = (id.group(), usize::from(id.ordinal()));
        let (operation, causal) = if group == source.group.identity {
            (
                source.group.operations.get(ordinal),
                ordinal < source.ordinal,
            )
        } else if let Some(record) = self.reachable.get(&group) {
            (record.operations.get(ordinal), source.group.knows(record))
        } else {
            (
                self.withheld
                    .get(&group)
                    .and_then(|withheld| withheld.operations.get(ordinal)),
                false,
            )
        };
        let Some(operation) = operation else {
            return unknown();
        };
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
        id: OperationId,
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
        container: Address,
        kind: ContainerKind,
    ) -> Result<(), Refusal> {
        let Address::Created(container) = container else {
            return (self.root_kind == kind)
                .then_some(())
                .ok_or(Refusal::ContainerKindMismatch);
        };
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
    fn judge_publication(&self, source: &OpRef, container: OperationId) -> Result<(), Refusal> {
        let Operation::ContainerCreate { .. } =
            self.site(source, container, Accepts::Create, false)?
        else {
            return Err(Refusal::ReferenceKindMismatch);
        };
        if container.group() != source.group.identity {
            return Err(Refusal::OwnerNotUnique);
        }
        Ok(())
    }

    fn judge_sequence_anchor(
        &self,
        source: &OpRef,
        anchor: Option<OperationId>,
    ) -> Result<(), Refusal> {
        anchor.map_or(Ok(()), |anchor| {
            self.within(source, anchor, Accepts::SequencePlacement, true)
                .map(drop)
        })
    }

    /// A tree placement: a parent node of this tree, and an anchor placed under that same parent.
    fn judge_tree_placement(
        &self,
        source: &OpRef,
        parent: Option<OperationId>,
        anchor: Option<OperationId>,
    ) -> Result<(), Refusal> {
        if let Some(parent) = parent {
            self.within(source, parent, Accepts::Node, false)?;
        }
        let Some(anchor) = anchor else {
            return Ok(());
        };
        let anchor_parent = match self.within(source, anchor, Accepts::TreePlacement, true)? {
            Operation::TreeInsert { parent_node_id, .. }
            | Operation::TreeMove { parent_node_id, .. } => *parent_node_id,
            _ => None,
        };
        if anchor_parent == parent {
            Ok(())
        } else {
            Err(Refusal::CrossContainerReference)
        }
    }

    /// The scalars of an insertion of this text a scalar may name an offset inside.
    fn insert_length(
        &self,
        source: &OpRef,
        insert: OperationId,
        anchor: bool,
    ) -> Result<usize, Refusal> {
        let Operation::TextInsert { text, .. } =
            self.within(source, insert, Accepts::TextInsert, anchor)?
        else {
            return Err(Refusal::ReferenceKindMismatch);
        };
        Ok(text.chars().count())
    }
}

fn within_insert(scalar: &ScalarId, length: usize) -> Result<(), Refusal> {
    if usize::from(scalar.scalar_offset) < length {
        Ok(())
    } else {
        Err(Refusal::ScalarOutOfRange)
    }
}

/// The group being judged: where each container it publishes is first named.
struct Own<'a> {
    operations: &'a [Operation],
    publications: &'a HashMap<OperationId, (&'a Operation, usize)>,
}

impl Own<'_> {
    /// Whether `container` is created by an operation of this group: its identity names this
    /// group's create at its ordinal.
    fn creates(&self, container: OperationId) -> bool {
        self.operations
            .get(usize::from(container.ordinal()))
            .is_some_and(|operation| {
                matches!(operation, Operation::ContainerCreate { id, .. } if *id == container)
            })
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
    pub(super) creates: HashMap<OperationId, usize>,
    /// Whether something the group writes would nest past [`FIELD_DEPTH`].
    pub(super) exceeds: bool,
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
fn reference_offsets(
    value: &CanonicalValue,
    offset: usize,
    visit: &mut impl FnMut(OperationId, usize),
) {
    match value {
        CanonicalValue::Container { container_id, .. } => visit(*container_id, offset),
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

/// Every container a group creates is owned by exactly one of its own publications, and no chain
/// of owners returns to where it started.
fn owners(operations: &[Operation]) -> Result<(), Refusal> {
    let creates: HashMap<OperationId, OperationId> = operations
        .iter()
        .filter_map(|operation| match operation {
            Operation::ContainerCreate { id, owner, .. } => Some((*id, *owner)),
            _ => None,
        })
        .collect();
    // Each create has at most one owning container, so the creates form a functional graph: a
    // walk that reaches a create an earlier walk finished ends without a cycle, and every create is
    // walked once.
    let mut finished: HashSet<OperationId> = HashSet::default();
    let mut walk: HashSet<OperationId> = HashSet::default();
    for (create, owner) in &creates {
        if owner == create {
            return Err(Refusal::OwnerNotUnique);
        }
        let mut cursor = *create;
        while let Some(owner) = creates.get(&cursor) {
            if finished.contains(&cursor) {
                break;
            }
            if !walk.insert(cursor) {
                return Err(Refusal::OwnershipCycle);
            }
            let Some(Address::Created(container)) = operations
                .get(usize::from(owner.ordinal()))
                .filter(|_| owner.group() == create.group())
                .and_then(Operation::container_id)
            else {
                break;
            };
            cursor = container;
        }
        finished.extend(walk.drain());
    }
    Ok(())
}
