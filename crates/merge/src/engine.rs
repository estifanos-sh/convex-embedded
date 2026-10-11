//! The incremental merge engine: materialized state that one operation extends.
//!
//! The engine keeps the answer instead of the derivation. A delivered group is folded into
//! per-container state once, and a read renders that state.

use crate::hash::HashSet;
use std::sync::Arc;

use imbl::Vector as PersistentVector;

use crate::hash::{PersistentMap, PersistentSet};

use crate::protocol::{
    Address, CanonicalValue, ContainerKind, Group, MarkBoundaryAffinity, Operation,
};
use crate::{GroupId, OperationId};

mod admission;
pub use admission::Refusal;
mod bind;
mod clock_tree;
mod container;
pub(crate) mod context;
pub use context::{empty_context_root, rescoped_roots};
mod arena;
mod few;
mod fold;
mod later;
pub use later::Later;
mod materialized;
pub use materialized::{
    Materialized, MaterializedMapEntry, MaterializedSequenceEntry, MaterializedTextMark,
    MaterializedTextScalar, MaterializedTreeEntry, TextProjectionChanges,
};
pub use text_scalars::MarkedScalars;
mod observed;
pub use observed::{Observed, ObservedMark, ObservedNode, ObservedText, ObservedTree};
pub(crate) mod order;
mod sequence;
mod state;
mod text;
mod text_keys;
mod text_mark_index;
mod text_mark_tree;
mod text_marks;
mod text_order;
mod text_runs;
mod text_scalars;
mod text_walk;
mod tree;
pub use tree::{TreeList, TreeView};
mod view;

use context::ContextClock;
use sequence::SequenceState;
use state::{CellState, CountState, MapState, SetState};
use text::{MarkWindow, TextSegment, TextState};
use tree::TreeState;
use view::Author;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ContainerActivity {
    Active,
    Dormant,
}

/// The priority order of the rule: height, then the group's identity (its actor's bytes, then
/// its counter), then the ordinal. A height past `u32::MAX` saturates there, as a `usize` one
/// already does in the browser module.
#[derive(Clone, Debug, Eq, Ord, PartialEq, PartialOrd)]
struct Priority {
    height: u32,
    group: GroupId,
    ordinal: u16,
}

const _: () = assert!(size_of::<Priority>() <= 32);

impl Priority {
    /// The greatest priority, above every operation's: a bound for ordered ranges.
    const MAX: Self = Self {
        height: u32::MAX,
        group: GroupId::MAX,
        ordinal: u16::MAX,
    };
}

/// What a group's author had already merged.
///
/// A chain of groups each standing on the one before it has the same closure as "everything
/// promoted earlier", so the common single-writer history needs no per-group set at all. Any
/// other group names its closure as one counter per actor, which is what its author's clock was.
enum Closure {
    Prefix,
    /// The author's context, shared with every group authored on the same clock.
    Clock(clock_tree::ClockTree),
}

struct GroupRecord {
    pub identity: GroupId,
    pub height: usize,
    pub sequence: usize,
    /// The decoded group, shared with whoever delivered it rather than copied.
    pub source: Arc<Group>,
    pub closure: Closure,
}

impl GroupRecord {
    fn operations(&self) -> &[Operation] {
        &self.source.operations
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "a group holds at most 256 operations"
    )]
    fn priority(&self, ordinal: usize) -> Priority {
        Priority {
            height: u32::try_from(self.height).unwrap_or(u32::MAX),
            group: self.identity,
            ordinal: ordinal as u16,
        }
    }

    fn knows(&self, other: &Self) -> bool {
        match &self.closure {
            Closure::Prefix => other.sequence < self.sequence,
            Closure::Clock(through) => through
                .get(&other.identity.actor())
                .is_some_and(|last| other.identity.counter() <= last.through_counter),
        }
    }

    #[expect(
        clippy::cast_possible_truncation,
        reason = "a group holds at most 256 operations"
    )]
    fn operation_id(&self, ordinal: usize) -> OperationId {
        OperationId::of(self.identity, ordinal as u16)
    }
}

/// What a withheld group waits on: a group not yet placed, or the facts of one an installed
/// image placed.
#[derive(Clone, Copy, Debug, Eq, Hash, PartialEq)]
enum Wait {
    Group(GroupId),
    Unlearned,
}

/// An operation as membership sets key it: its identity, which orders as its group and ordinal.
type OpKey = OperationId;

const _: () = assert!(size_of::<OpKey>() <= 26);

#[derive(Clone)]
struct OpRef {
    pub group: Arc<GroupRecord>,
    pub ordinal: usize,
}

impl OpRef {
    fn operation(&self) -> &Operation {
        &self.group.operations()[self.ordinal]
    }

    #[must_use]
    fn priority(&self) -> Priority {
        self.group.priority(self.ordinal)
    }

    fn key(&self) -> OpKey {
        self.id()
    }

    fn id(&self) -> OperationId {
        self.group.operation_id(self.ordinal)
    }

    /// Whether this operation's author had merged `other` when writing it: a group in the
    /// closure, or an earlier ordinal of its own group.
    fn saw(&self, other: &Self) -> bool {
        self.group.knows(&other.group)
            || (self.group.identity == other.group.identity && other.ordinal < self.ordinal)
    }
}

fn collect_value_containers(value: &CanonicalValue, into: &mut Vec<OperationId>) {
    match value {
        CanonicalValue::Container { container_id, .. } => into.push(*container_id),
        CanonicalValue::Array { items } => {
            for item in items {
                collect_value_containers(item, into);
            }
        }
        CanonicalValue::Object { entries } => {
            for entry in entries {
                collect_value_containers(&entry.value, into);
            }
        }
        _ => {}
    }
}

fn referenced_containers(operation: &Operation) -> Vec<Address> {
    let mut published = Vec::new();
    if let Some(value) = operation.written() {
        collect_value_containers(value, &mut published);
    }
    operation
        .container_id()
        .into_iter()
        .chain(published.into_iter().map(Address::Created))
        .collect()
}

fn implied_kind(operation: &Operation) -> Option<ContainerKind> {
    match operation {
        Operation::CellAssign { .. } => Some(ContainerKind::Cell),
        Operation::CountAdd { .. } => Some(ContainerKind::Count),
        Operation::SetAdd { .. } | Operation::SetRetract { .. } => Some(ContainerKind::Set),
        Operation::MapAssign { .. } | Operation::MapRetract { .. } => Some(ContainerKind::Map),
        Operation::TextInsert { .. }
        | Operation::TextRetract { .. }
        | Operation::TextMarkAssign(_)
        | Operation::TextMarkRetract { .. } => Some(ContainerKind::Text),
        Operation::ContainerCreate { .. }
        | Operation::SequenceInsert(_)
        | Operation::SequenceMove { .. }
        | Operation::SequenceRetract { .. }
        | Operation::TreeInsert(_)
        | Operation::TreeMove(_)
        | Operation::TreeRetract { .. }
        | Operation::Elided { .. } => None,
    }
}

/// The large states sit behind a box, as text and tree do, so a cell's or count's slot pays for
/// its own state rather than a sequence's.
#[derive(Clone)]
enum KindState {
    Cell(Box<CellState>),
    Count(CountState),
    Set(Box<SetState>),
    Map(Box<MapState>),
    Sequence(Box<SequenceState>),
    Text(Box<TextState>),
    Tree(Box<TreeState>),
}

const _: () = assert!(size_of::<KindState>() <= 80);

impl KindState {
    fn new(kind: ContainerKind, seed: [u8; 16]) -> Self {
        match kind {
            ContainerKind::Count => Self::Count(CountState::default()),
            ContainerKind::Set => Self::Set(Box::default()),
            ContainerKind::Map => Self::Map(Box::default()),
            ContainerKind::Sequence => Self::Sequence(Box::default()),
            ContainerKind::Text => Self::Text(Box::new(TextState::seeded(seed))),
            ContainerKind::Tree => Self::Tree(Box::default()),
            ContainerKind::Cell => Self::Cell(Box::default()),
        }
    }

    fn observed(&self) -> Observed {
        match self {
            Self::Cell(state) => state.observed(),
            Self::Count(state) => state.observed(),
            Self::Set(state) => state.observed(),
            Self::Map(state) => state.observed(),
            Self::Sequence(state) => state.observed(),
            Self::Text(state) => state.observed(),
            Self::Tree(state) => state.observed(),
        }
    }

    /// Whether `id` is an operation this container renders.
    fn is_materialized(&self, id: OperationId) -> bool {
        match self {
            Self::Cell(state) => state.is_materialized(id),
            Self::Set(state) => state.is_materialized(id),
            Self::Map(state) => state.is_materialized(id),
            Self::Sequence(state) => state.is_materialized(id),
            Self::Tree(state) => state.is_materialized(id),
            Self::Count(_) | Self::Text(_) => false,
        }
    }

    /// Whether no operation's rendering flipped since activation last asked.
    fn unmoved(&self) -> bool {
        match self {
            Self::Cell(state) => state.unmoved(),
            Self::Set(state) => state.unmoved(),
            Self::Map(state) => state.unmoved(),
            Self::Sequence(state) => state.unmoved(),
            Self::Tree(state) => state.unmoved(),
            Self::Count(_) | Self::Text(_) => true,
        }
    }

    /// The operations whose rendering flipped since activation last asked; a kind that owns
    /// nothing answers `None`.
    fn take_moved(&mut self) -> Option<HashSet<OperationId>> {
        match self {
            Self::Cell(state) => Some(state.take_moved()),
            Self::Set(state) => Some(state.take_moved()),
            Self::Map(state) => Some(state.take_moved()),
            Self::Sequence(state) => Some(state.take_moved()),
            Self::Tree(state) => Some(state.take_moved()),
            Self::Count(_) | Self::Text(_) => None,
        }
    }
}

/// A slot is shared between forks and copied only when one of them writes it.
#[derive(Clone)]
struct Slot {
    /// Membership as the container-activation fixpoint reads it: every visible operation, before
    /// any container reference is checked. The reference derives activation from exactly this set
    /// and only then filters what it renders, so the two cannot be one structure. A count or a
    /// text owns nothing activation reads, so it keeps none.
    raw: Option<KindState>,
    /// Membership as a read renders it: visible operations whose container references all resolve.
    out: KindState,
}

impl Slot {
    fn new(kind: ContainerKind, seed: [u8; 16]) -> Self {
        Self {
            raw: (!matches!(kind, ContainerKind::Count | ContainerKind::Text))
                .then(|| KindState::new(kind, seed)),
            out: KindState::new(kind, seed),
        }
    }
}

#[derive(Clone)]
struct CreateRecord {
    kind: ContainerKind,
    owner: OperationId,
    /// The level the container renders at, fixed by its one publication; `None` when an owner's
    /// own depth was not known when it was created.
    depth: Option<usize>,
}

/// One field's materialized state, extended one group at a time.
#[derive(Clone)]
pub struct Engine {
    lineage: [u8; 32],
    /// The host's random key for the shapes a peer must not steer, such as the mark treap's
    /// weights. Nothing rendered, encoded or compared depends on it.
    seed: [u8; 16],
    root_kind: ContainerKind,
    withheld: PersistentMap<GroupId, Arc<Group>>,
    blocked: PersistentMap<GroupId, HashSet<Wait>>,
    waiters: PersistentMap<Wait, Vec<GroupId>>,
    /// What a ready group's context root resolved to when it was scheduled, for its promotion.
    resolved: PersistentMap<GroupId, context::Context>,
    /// Withheld groups delivered as trusted, whose roots are not derived when they resolve.
    trusted: PersistentSet<GroupId>,
    context: ContextClock,
    ready: Vec<GroupId>,
    reachable: PersistentMap<GroupId, Arc<GroupRecord>>,
    order: PersistentVector<Arc<GroupRecord>>,
    coverage: PersistentMap<OperationId, Arc<[OperationId]>>,
    windows: PersistentMap<OperationId, Arc<MarkWindow>>,
    /// Marks whose named run skips a scalar their author held: admitted, applying nothing.
    skipped: PersistentMap<OperationId, OpRef>,
    slots: PersistentMap<Address, Arc<Slot>>,
    creates: PersistentMap<OperationId, CreateRecord>,
    /// The container each bound operation that publishes a container writes: only such an
    /// operation can own one.
    op_container: PersistentMap<OperationId, Address>,
    /// Every operation the containers that are not always active must re-examine when their
    /// activity flips; the root is always active, so its own operations are not listed.
    references: PersistentMap<Address, PersistentSet<OpKey>>,
    active: PersistentSet<Address>,
    /// The dynamic containers each container's operations publish, by the owner's container. A
    /// container whose create was taken back stays listed: activation reads it as dormant.
    owned: PersistentMap<Address, PersistentSet<OperationId>>,
    /// The dynamic containers each owner operation publishes, so activation re-examines only the
    /// children of the owners a write moved.
    created_by: PersistentMap<OperationId, PersistentSet<OperationId>>,
    /// The children of each container whose create was taken back; activation always re-examines
    /// them, so they go dormant with their create.
    uncreated: PersistentMap<Address, PersistentSet<OperationId>>,
    /// Containers whose operations changed since activation was last brought in line with them.
    activity_dirty: PersistentSet<Address>,
    /// Every bound operation, and whether it renders.
    bound: PersistentMap<OpKey, bool>,
    chain_intact: bool,
    /// The last delivery of each id admission turned away, with why; none of its operations ever
    /// folds, and a later delivery of the id is judged afresh.
    refused: PersistentMap<GroupId, Refusal>,
}

impl Engine {
    /// A field whose root is of `kind`, with no history. `seed` is a random key the host draws
    /// for this engine, so a peer cannot choose the shape of what it balances.
    #[must_use]
    pub fn new(kind: ContainerKind, seed: [u8; 16]) -> Self {
        let mut engine = Self {
            lineage: [0; 32],
            seed,
            root_kind: kind,
            withheld: PersistentMap::default(),
            blocked: PersistentMap::default(),
            waiters: PersistentMap::default(),
            resolved: PersistentMap::default(),
            trusted: PersistentSet::default(),
            context: ContextClock::new(),
            ready: Vec::new(),
            reachable: PersistentMap::default(),
            order: PersistentVector::new(),
            coverage: PersistentMap::default(),
            windows: PersistentMap::default(),
            skipped: PersistentMap::default(),
            slots: PersistentMap::default(),
            creates: PersistentMap::default(),
            op_container: PersistentMap::default(),
            references: PersistentMap::default(),
            active: PersistentSet::default(),
            owned: PersistentMap::default(),
            created_by: PersistentMap::default(),
            uncreated: PersistentMap::default(),
            activity_dirty: PersistentSet::default(),
            bound: PersistentMap::default(),
            chain_intact: true,
            refused: PersistentMap::default(),
        };
        engine.ensure_slot(Address::Root, kind);
        engine.active.insert(Address::Root);
        engine
    }

    /// The field a state image describes, with a root of `kind`: its groups placed
    /// at the heights it gives them, its clock at the cut it names, and every context that clock
    /// names interned, each checked against the root it is filed under. Install costs what the
    /// image carries, never the history behind it.
    pub fn install(kind: ContainerKind, bytes: &[u8], seed: [u8; 16]) -> Result<Self, Refusal> {
        let image = crate::image::Image::decode(bytes).map_err(|error| error.refusal())?;
        Self::installed(kind, &image, seed)
    }

    /// The field a decoded state image describes, as [`Self::install`] reads it: a caller that
    /// already decoded the image, or read it a piece at a time, installs from what it holds, and
    /// the engine shares the image's groups rather than keep a second copy of each.
    pub fn installed(
        kind: ContainerKind,
        image: &crate::image::Image,
        seed: [u8; 16],
    ) -> Result<Self, Refusal> {
        let mut engine = Self::new(kind, seed).scoped(image.lineage);
        engine.learn_clock(&image.filed(), &image.bodies())?;
        engine.context.install(&image.clock);
        engine.chain_intact = false;
        for kept in &image.groups {
            engine.install_group(kept);
        }
        for (container, sum) in &image.counts {
            engine.ensure_slot(*container, ContainerKind::Count);
            if let Some(slot) = engine.slots.get_mut(container).map(Arc::make_mut) {
                if let KindState::Count(state) = &mut slot.out {
                    state.start(sum);
                }
            }
        }
        Ok(engine)
    }

    /// Learn the heights and cuts of placed groups an installed image did not carry, and the
    /// contexts they stood on, so a group whose witness names them resolves; every group waiting
    /// on such facts is judged again.
    pub fn learn(
        &mut self,
        facts: &[crate::image::Fact],
        contexts: &[([u8; 32], &[u8])],
        nodes: &[&[u8]],
    ) -> Result<(), Refusal> {
        self.learn_clock(contexts, nodes)?;
        for fact in facts {
            self.context.learn(fact);
        }
        self.release(Wait::Unlearned);
        self.drain();
        Ok(())
    }

    /// What a replica standing on an image needs to resolve `group`'s witness, read off this
    /// engine's clock as one learned section (`image::Learned`): the fact of every group the
    /// witness names, the contexts they stood on and those tries' nodes, each once. A named group
    /// this engine never placed is left out; the learner holds it or cannot judge the group.
    #[must_use]
    pub fn learned_for(&self, group: &Group) -> Vec<u8> {
        let mut facts = Vec::new();
        let mut contexts: Vec<([u8; 32], Vec<u8>)> = Vec::new();
        let mut nodes: Vec<Vec<u8>> = Vec::new();
        let mut filed: HashSet<Vec<u8>> = HashSet::default();
        let mut seen_facts: HashSet<crate::image::Fact> = HashSet::default();
        let mut seen_roots: HashSet<[u8; 32]> = HashSet::default();
        for (actor, counter) in context::ContextClock::named(&group.witness) {
            let Some((fact, context)) = self.context.exported(actor, counter) else {
                continue;
            };
            if seen_facts.insert(fact) {
                facts.push(fact);
            }
            let Some((root, summary, bodies)) = context else {
                continue;
            };
            if !seen_roots.insert(root) {
                continue;
            }
            contexts.push((root, summary));
            for body in bodies {
                if filed.insert(body.clone()) {
                    nodes.push(body);
                }
            }
        }
        crate::image::Learned {
            facts,
            contexts: contexts
                .iter()
                .map(|(root, summary)| (*root, summary.as_slice()))
                .collect(),
            nodes: nodes.iter().map(Vec::as_slice).collect(),
        }
        .encode()
    }

    fn learn_clock(
        &mut self,
        contexts: &[([u8; 32], &[u8])],
        nodes: &[&[u8]],
    ) -> Result<(), Refusal> {
        let mut stored =
            clock_tree::Stored::new(nodes.iter().copied()).ok_or(Refusal::NonCanonical)?;
        let scope = ContextClock::scope(&self.lineage);
        for (root, summary) in contexts {
            let tree = clock_tree::ClockTree::stored(summary, &mut stored)
                .ok_or(Refusal::ContextMismatch)?;
            if crate::checkpoint::context_digest(&scope, &tree.root()) != *root {
                return Err(Refusal::ContextMismatch);
            }
            self.context.intern(*root, tree);
        }
        Ok(())
    }

    /// The same field scoped to the canonical lineage key `lineage`: a group whose frame names
    /// another field's key is refused as `foreignField`. A new engine is scoped to the all-zero
    /// key, which no field derives.
    #[must_use]
    pub const fn scoped(mut self, lineage: [u8; 32]) -> Self {
        self.lineage = lineage;
        self
    }

    /// The canonical lineage key this field is scoped to, which a group authored for it carries.
    #[must_use]
    pub const fn lineage(&self) -> [u8; 32] {
        self.lineage
    }

    /// The causal-context root a group authored against this engine's state commits to, bound to
    /// the lineage this field is scoped to.
    #[must_use]
    pub fn context_root(&self) -> [u8; 32] {
        self.context.root(&self.lineage)
    }

    /// The witness of [`Self::context_root`] a group `actor` authors here carries: against the
    /// nearest base this engine holds, so its size is what changed since, not the clock's width.
    #[must_use]
    pub fn context_witness(&self, actor: &[u8; 16]) -> crate::witness::Witness {
        self.context.witness(actor)
    }

    /// One root or created container.
    #[must_use]
    pub const fn container(&self, id: Address) -> container::Container<'_> {
        container::Container { engine: self, id }
    }

    /// The rendered value of every active container.
    #[must_use]
    pub const fn materialized(&self) -> Materialized<'_> {
        Materialized { engine: self }
    }

    /// Fold one delivered group into the materialized state.
    ///
    /// A group whose causal dependencies have not arrived is withheld and promoted when they do,
    /// so a caller may deliver in whatever order the transport produces. A group carrying a
    /// causal-context root is withheld the same way until this engine reaches the state that root
    /// names — which, for a root no delivery can produce here, is never. That is a refusal rather
    /// than a guess: placing a group whose author's view cannot be resolved would order it one way
    /// on this replica and another on one that could resolve it.
    /// Record that a projection of the text `container_id` as it stands has been written, so
    /// [`Materialized::text_unprojected`] reports only changes after it.
    pub fn text_projected(&mut self, container_id: Address) {
        if let Some(slot) = self.slots.get_mut(&container_id).map(Arc::make_mut) {
            if let KindState::Text(state) = &mut slot.out {
                state.projected();
            }
        }
    }

    pub fn deliver(&mut self, group: &Group) {
        self.deliver_as(group, false, Later::default());
    }

    /// Deliver a group whose context root this replica verified when it first held it, so the
    /// root is not derived again: what rebuilding an engine from the frames a field keeps costs.
    pub fn deliver_trusted(&mut self, group: &Group) {
        self.deliver_as(group, true, Later::default());
    }

    /// Deliver one group of an update, knowing the groups the update carries after it: a group
    /// naming one of those names work that cannot precede it.
    pub fn deliver_in(&mut self, group: &Group, trusted: bool, later: Later<'_>) {
        self.deliver_as(group, trusted, later);
    }

    /// [`Self::deliver_in`] for a group handed over whole: a caller that keeps no copy of its own
    /// lets placement drop the witness, and reads the group back with [`Self::held`].
    pub fn deliver_shared(&mut self, group: Arc<Group>, trusted: bool, later: Later<'_>) {
        if self.accepts(&group, later) {
            self.enqueue(group, trusted);
            self.drain();
        }
    }

    /// The group `id` as this engine holds it: placed, with its witness dropped when the engine
    /// held the only copy, or withheld.
    #[must_use]
    pub fn held(&self, id: &GroupId) -> Option<Arc<Group>> {
        self.reachable
            .get(id)
            .map(|record| Arc::clone(&record.source))
            .or_else(|| self.withheld.get(id).cloned())
    }

    fn deliver_as(&mut self, group: &Group, trusted: bool, later: Later<'_>) {
        if self.accepts(group, later) {
            self.enqueue(Arc::new(group.clone()), trusted);
            self.drain();
        }
    }

    /// Whether a delivered group is new and passes the judgement of its delivery, recording the
    /// refusal when it does not.
    fn accepts(&mut self, group: &Group, later: Later<'_>) -> bool {
        let (actor, counter) = (group.id.actor(), group.id.counter());
        if self.reachable.contains_key(&group.id)
            || self.withheld.contains_key(&group.id)
            || self.context.installed(&actor, counter)
        {
            return false;
        }
        // A refusal claims no identity: the refused bytes may have forged this id, so every
        // delivery is judged on its own bytes and answers only for itself.
        self.refused.remove(&group.id);
        let verdict = if group.lineage == self.lineage {
            Self::judge_delivery(group, (actor, counter), later)
        } else {
            Err(Refusal::ForeignField)
        };
        if let Err(refusal) = verdict {
            self.refuse(&group.id, refusal);
            return false;
        }
        true
    }

    #[cold]
    #[inline(never)]
    fn refuse(&mut self, group_id: &GroupId, refusal: Refusal) {
        self.refused.insert(*group_id, refusal);
    }

    /// Whether a delivered group is applied rather than withheld.
    #[must_use]
    pub fn applied(&self, group_id: &GroupId) -> bool {
        self.reachable.contains_key(group_id)
            || self
                .context
                .installed(&group_id.actor(), group_id.counter())
    }

    /// What the active container `id` renders, or `None` when no active container has that id.
    #[must_use]
    pub fn observed(&self, id: Address) -> Option<Observed> {
        self.renders(id)
            .then(|| self.slots.get(&id))
            .flatten()
            .map(|slot| slot.out.observed())
    }

    /// Whether container `id` renders, which [`Self::observed`] answers with its whole value.
    #[must_use]
    pub fn renders(&self, id: Address) -> bool {
        let rendered = match id {
            Address::Root => true,
            Address::Created(created) => {
                self.creates.contains_key(&created) && self.active.contains(&id)
            }
        };
        rendered && self.slots.contains_key(&id)
    }

    fn ensure_slot(&mut self, container_id: Address, kind: ContainerKind) {
        if self.slots.contains_key(&container_id) {
            return;
        }
        self.slots
            .insert(container_id, Arc::new(Slot::new(kind, self.seed)));
    }
}
