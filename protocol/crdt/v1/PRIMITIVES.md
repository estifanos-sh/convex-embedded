# Low-level public CRDT primitives

This document fixes the custom engine's normative v1 **mutation algebra**, including the fixture-proved
text-mark boundary-affinity rule below. It is deliberately smaller than an editor API: only
operations that must capture causal intent, stable identity, placement, ownership, or atomicity are
mutations. [`BINDING.md`](./BINDING.md) separately records the reviewed normative v1 contract for
field binding, bounded materialized reads, stable-position navigation, materialized changes,
and refusal recovery. Its v4 fixtures and independent review have passed; it remains unexported
until production adapters satisfy the separate implementation gates.

The package does not export these handles yet. The readable `CCRD/v1` corpus, independent
TypeScript and Rust reference subjects, and test authoring model prove merge semantics; none is a
production handle implementation.

## Vocabulary

The seven container kinds are `register`, `count`, `set`, `map`, `sequence`, `text`, and `tree`.
`register` is the scalar last-priority register; `value` is data, not a container noun.

The complete mutation verb set is `create`, `assign`, `add`, `insert`, `move`, and `retract`:

| Verb      | Exact CRDT meaning                                                                                                                            |
| --------- | --------------------------------------------------------------------------------------------------------------------------------------------- |
| `create`  | Create a non-positional durable causal identity: an ordinary atomic group or an owned dynamic container.                                      |
| `assign`  | Author a register contribution. Priority chooses the observed contribution; this is not entity `update` or `upsert`.                          |
| `add`     | Author an exact commutative contribution: a signed count delta or one set-membership dot.                                                     |
| `insert`  | Create ordered content at one stable causal position. Sequence elements, text scalars, and tree nodes use this verb.                          |
| `move`    | Author a new placement for an existing element or node. Moving never resurrects a retracted identity.                                         |
| `retract` | Author absence against the frozen author view. It preserves causal identities and history and does not cover unseen concurrent contributions. |

`remove` is intentionally absent. Public entity `remove` and maintenance `crdt.remove` permanently
remove addressed durable state. A CRDT retraction does neither.

The registered identity nouns are `group`, `container`, `operation`, `element`, `scalar`, `node`,
and `position`. The primary identity returned by an operation is bare `id`; the creating or related
operation is `operationId`. Sequence insertion returns an `ElementId` as `id`, tree insertion a
`NodeId`, movement a `PositionId`, and container creation a `ContainerId`.

The registered semantic name is `group.actor-scoped-visibility`. A visibility assignment is
replicated durable traffic, while its authority and target are restricted to the same actor session.
“Local” is reserved for device-local policy such as an application's history stack.

## Shared values and identities

The signatures below are language-neutral TypeScript notation. They use values an application can
actually construct. `opaque` means a nominal binding-owned identity, not a TypeScript keyword or a
string alias.

```ts
type Epoch = opaque;
type CausalIdentityKey = string & opaque;
interface CausalIdentity<Scope, Kind> {
  readonly bytes: ArrayBuffer;
  readonly key: CausalIdentityKey;
  readonly __scope?: Scope;
  readonly __kind?: Kind;
}
type GroupId<Scope> = CausalIdentity<Scope, "group">; // CCGI/v1
type ContainerId<Scope, Kind extends ContainerKind> = CausalIdentity<Scope, `container:${Kind}`>;
type OperationId<Scope> = CausalIdentity<Scope, "operation">;
type ElementId<Scope> = CausalIdentity<Scope, "element">;
type NodeId<Scope> = CausalIdentity<Scope, "node">;
type PositionId<Scope, Kind extends "sequence" | "tree"> = CausalIdentity<
  Scope,
  `position:${Kind}`
>;

type ContainerKind = "register" | "count" | "set" | "map" | "sequence" | "text" | "tree";

interface ContainerRef<Scope, Kind extends ContainerKind> {
  readonly id: ContainerId<Scope, Kind>;
  readonly kind: Kind;
}

type AnyContainerRef<Scope> = {
  [Kind in ContainerKind]: ContainerRef<Scope, Kind>;
}[ContainerKind];

type CrdtValue<Scope> =
  | null
  | boolean
  | string
  | bigint
  | number
  | ArrayBuffer
  | AnyContainerRef<Scope>
  | readonly CrdtValue<Scope>[]
  | Readonly<{ [key: string]: CrdtValue<Scope> }>;

interface ScalarSelector<Scope> {
  readonly operationId: OperationId<Scope>;
  readonly scalarOffset: number;
}
interface ScalarId<Scope> extends ScalarSelector<Scope> {
  readonly bytes: ArrayBuffer;
  readonly key: CausalIdentityKey;
}

type PositionAffinity = "left" | "right";

declare const positionBrand: unique symbol;
interface PositionToken<Scope, Kind extends "sequence" | "text" | "tree"> {
  readonly bytes: ArrayBuffer;
  readonly key: CausalIdentityKey;
  readonly [positionBrand]: readonly [Scope, Kind];
}

type SequencePosition<Scope> = PositionToken<Scope, "sequence">;
type TextPosition<Scope> = PositionToken<Scope, "text">;
type TreePosition<Scope> = PositionToken<Scope, "tree">;
```

`bigint` is the TypeScript exact-integer currency, including count deltas. Bounded sizes, Unicode
scalar offsets, and page indexes are ordinary `number` values validated as safe non-negative
integers and against their operation-specific limit. `scalarOffset` is a Unicode-scalar offset,
never a UTF-16 code-unit offset. A binding copies an `ArrayBuffer` at the call boundary.

This union fixes application value categories. [`PRODUCTION-BODY-CODEC.md`](./PRODUCTION-BODY-CODEC.md)
specifies the normative v1 production bytes for recursive values, canonical NaN, infinities, distinct
`0`/`-0`, and copied byte ownership; the package runtime remains blocked until independent
production decoders and decoded-byte admission satisfy the implementation gate. The readable
fixture codec's encoding is not silently promoted into the package API.

An inserted text scalar has `ScalarId = (operationId, scalarOffset)`. An inserted sequence element's
`ElementId` and initial `PositionId`, a tree node's `NodeId` and initial `PositionId`, and a dynamic
container's `ContainerId` are distinct nominal views of their creating operation. Their internal
bytes may coincide; their public types do not.

Every causal identity is a copy-owned structured-cloneable opaque `{ bytes: ArrayBuffer, key }`
wrapper. `bytes` is the complete scoped binding token, not the raw protocol identity; each return
and argument boundary copies it. Comparing immutable keys is identity equality and supplies a stable UI/Map key across clone,
persistence, close, and reopen; object-reference equality is never meaningful. `key` is read-only
diagnostic currency, not an accepted identity argument and not a constructor. Every argument
boundary copies and validates the wrapper's sealed lineage, binding epoch, nominal kind, raw
identity, and current-state membership. The runtime exports no token constructor, decoder, actor,
counter, or raw-id parser. Restore preserves raw state identities but invalidates old wrappers;
fresh reads wrap the retained raw identity under the new epoch and therefore return a new key.

`ScalarSelector` is intentionally the one structurally constructible causal selector: one text
insertion returns an operation id and scalar count, so callers derive offsets without receiving
thousands of objects. A materialized read returns the corresponding opaque `ScalarId` with its
binding-derived `key`; authoring and mark reads accept the structural selector. Runtime admission
still validates that the operation belongs to the same text container, field, and epoch, and that
`scalarOffset` is within that insertion's Unicode-scalar count and the v1 maximum. A forged or
out-of-range pair rejects as `scalarOutOfRange` or the narrower provenance failure; structural
construction is not an escape from identity validation.

A position is an opaque copy-owned byte token, not a public object containing the protocol's
`afterPositionId` or `afterScalarId`. Its canonical payload seals version, position kind, field
lineage, epoch, root/dynamic container address, the tree parent when applicable, and exactly one of
`start`, `end`, `left(anchor)`, or `right(anchor)`. Sequence/tree anchors are historical
`PositionId` values and text anchors are `ScalarId` values. The binding copies `bytes` on return and
input. No JSON/base64 adapter, token constructor, or raw decoder is part of the kernel.

## Field and atomic-group boundary

Every authorized field has exactly one schema-typed root container and one epoch. Callers acquire
that root as `field.root`. The environment-specific authorization adapter that produces `field` is
intentionally not named here; this kernel contract begins with an already-authorized field.

```ts
interface AuthorizedField<
  Scope,
  RootKind extends ContainerKind,
  RootValue extends CrdtValue<Scope>,
> {
  readonly epoch: Epoch;
  readonly root: ContainerHandleFor<Scope, RootKind, RootValue>;
  readonly group: GroupSurface<Scope>;
  readonly container: ContainerSurface<Scope>;
}

interface GroupSurface<Scope> {
  create<Result>(args: {
    operations: (group: GroupAuthor<Scope>) => Result extends PromiseLike<unknown> ? never : Result;
  }): Promise<{ id: GroupId<Scope>; result: Result }>;
}
```

`Scope` is a hidden runtime identity and type brand for exactly one field lineage and epoch.
`GroupAuthor<Scope>` is a callback capability, not a public raw token. A group accepts handles and
refs with that exact scope only. It may span the root and any dynamic containers owned by that root,
but never another field or epoch. Cross-field atomicity belongs solely to the outer replicated
mutation replay bundle; the CRDT kernel offers no cross-field group.

`group.create` reserves one group identity before `operations` runs, captures one epoch and causal
author view, and publishes all operations atomically. Methods below are synchronous inside that
captured view. Returned identities become durable only when the promise resolves. A throw,
validation refusal, empty group, resource refusal, process termination, or abandonment publishes
nothing and permanently spends the reserved actor counter.

The first refused staged operation poisons that captured group even if application code catches its
ordinary error and continues. Callback completion cannot turn a previously refused operation into
publication; otherwise a caught wrong-scope, wrong-kind, or reentrant call would become a partial
commit escape hatch.

The callback return type excludes every `PromiseLike`, and runtime validation rejects every
thenable before it can publish. The captured author becomes invalid when the callback returns, so a
continuation after `await` cannot stage work. Nested or reentrant `group.create` and
`group.visibility.assign` during an active ordinary group reject; they neither join nor publish
beside that group.

The callback capability exposes no public `commit` or `abort`; callback completion and promise
settlement are the complete boundary. There is no public `transact` alias.

## Complete mutation matrix

Each handle carries its `Scope`, kind, container identity, and epoch. None is repeated in method
arguments. Every causal identity and position carries the same hidden `Scope`; sequence and tree
position identities also carry distinct kind brands. Bindings reject an identity minted by another
field, epoch, container, or causal kind at runtime, including same-kind identities whose TypeScript
brand was bypassed.

```ts
interface OperationResult<Scope> {
  id: OperationId<Scope>;
}

interface SequenceInsertResult<Scope> {
  id: ElementId<Scope>;
  operationId: OperationId<Scope>;
  positionId: PositionId<Scope, "sequence">;
}

interface PositionResult<Scope, Kind extends "sequence" | "tree"> {
  id: PositionId<Scope, Kind>;
  operationId: OperationId<Scope>;
}

interface TextInsertResult<Scope> {
  id: OperationId<Scope>;
  scalarCount: number;
}

interface TreeInsertResult<Scope> {
  id: NodeId<Scope>;
  operationId: OperationId<Scope>;
  positionId: PositionId<Scope, "tree">;
}

interface RegisterHandle<Scope, Value extends CrdtValue<Scope>> {
  assign(args: { group: GroupAuthor<Scope>; value: Value }): OperationResult<Scope>;
}

interface CountHandle<Scope> {
  add(args: { group: GroupAuthor<Scope>; delta: bigint }): OperationResult<Scope>;
}

interface SetHandle<Scope, Value extends CrdtValue<Scope>> {
  add(args: { group: GroupAuthor<Scope>; value: Value }): OperationResult<Scope>;
  retract(args: { group: GroupAuthor<Scope>; value: Value }): OperationResult<Scope>;
}

interface MapHandle<Scope, Value extends CrdtValue<Scope>> {
  assign(args: { group: GroupAuthor<Scope>; key: string; value: Value }): OperationResult<Scope>;
  retract(args: { group: GroupAuthor<Scope>; key: string }): OperationResult<Scope>;
}

interface SequenceHandle<Scope, Value extends CrdtValue<Scope>> {
  insert(args: {
    group: GroupAuthor<Scope>;
    position: SequencePosition<Scope>;
    value: Value;
  }): SequenceInsertResult<Scope>;
  move(args: {
    group: GroupAuthor<Scope>;
    elementId: ElementId<Scope>;
    position: SequencePosition<Scope>;
  }): PositionResult<Scope, "sequence">;
  retract(args: { group: GroupAuthor<Scope>; elementId: ElementId<Scope> }): OperationResult<Scope>;
}

interface TextMarkAffinity {
  start: "fixed" | "expand";
  end: "fixed" | "expand";
}

interface TextMarkHandle<Scope> {
  assign(args: {
    group: GroupAuthor<Scope>;
    scalarIds: readonly ScalarSelector<Scope>[];
    key: string;
    value: CrdtValue<Scope>;
    affinity: TextMarkAffinity;
  }): OperationResult<Scope>;
  retract(args: {
    group: GroupAuthor<Scope>;
    scalarIds: readonly ScalarSelector<Scope>[];
    key: string;
    affinity: TextMarkAffinity;
  }): OperationResult<Scope>;
}

interface TextHandle<Scope> {
  insert(args: {
    group: GroupAuthor<Scope>;
    position: TextPosition<Scope>;
    text: string;
  }): TextInsertResult<Scope>;
  retract(args: {
    group: GroupAuthor<Scope>;
    scalarIds: readonly ScalarSelector<Scope>[];
  }): OperationResult<Scope>;
  readonly mark: TextMarkHandle<Scope>;
}

interface TreeHandle<Scope, Value extends CrdtValue<Scope>> {
  insert(args: {
    group: GroupAuthor<Scope>;
    position: TreePosition<Scope>;
    value: Value;
  }): TreeInsertResult<Scope>;
  move(args: {
    group: GroupAuthor<Scope>;
    nodeId: NodeId<Scope>;
    position: TreePosition<Scope>;
  }): PositionResult<Scope, "tree">;
  retract(args: { group: GroupAuthor<Scope>; nodeId: NodeId<Scope> }): OperationResult<Scope>;
}

type ContainerHandleFor<
  Scope,
  Kind extends ContainerKind,
  Value extends CrdtValue<Scope> = CrdtValue<Scope>,
> = Kind extends "register"
  ? RegisterHandle<Scope, Value>
  : Kind extends "count"
    ? CountHandle<Scope>
    : Kind extends "set"
      ? SetHandle<Scope, Value>
      : Kind extends "map"
        ? MapHandle<Scope, Value>
        : Kind extends "sequence"
          ? SequenceHandle<Scope, Value>
          : Kind extends "text"
            ? TextHandle<Scope>
            : TreeHandle<Scope, Value>;
```

`set.retract` and `map.retract` derive and freeze complete observed coverage from the group's
captured causal cut plus earlier operations in that group. Text retraction and marks receive exact
Unicode-scalar identities, never numeric ranges. Sequence and tree mutations receive causal
positions, never array indexes.

## Dynamic containers

```ts
interface ContainerCreateResult<Scope, Kind extends ContainerKind> {
  id: ContainerId<Scope, Kind>;
  operationId: OperationId<Scope>;
  ref: ContainerRef<Scope, Kind>;
  handle: ContainerHandleFor<Scope, Kind>;
}

interface ContainerSurface<Scope> {
  create<Kind extends ContainerKind>(args: {
    group: GroupAuthor<Scope>;
    kind: Kind;
  }): ContainerCreateResult<Scope, Kind>;

  get<Kind extends ContainerKind>(args: {
    ref: ContainerRef<Scope, Kind>;
  }): Promise<
    { state: "active"; handle: ContainerHandleFor<Scope, Kind> } | { state: "dormant" } | null
  >;
}
```

### Text-mark boundary affinity

Every mark assignment and retraction carries both required affinity bits. The kernel supplies no
default and registers no global per-key style configuration. `start: "expand"` includes insertions
at the captured leading boundary; `end: "expand"` includes insertions at the trailing boundary.
`"fixed"` excludes insertions at that boundary. Editor policy such as inclusive bold or
non-inclusive links maps to these bits above the kernel.

`scalarIds` is nonempty, duplicate-free, and one contiguous range in the group's frozen visible
text order. Discontiguous styling is multiple operations in the same atomic group. The engine
derives paired zero-width start/end anchors from that range. Let `first` and `last` be the range's
outer scalars, and let `before` and `after` be their visible predecessor and successor in that frozen
view. The start anchor is the right-historical anchor at `first` when `start` is `fixed`, or the
left-historical anchor at `before` (absolute start when absent) when it is `expand`. The end anchor is
the left-historical anchor at `last` when `end` is `fixed`, or the right-historical anchor at `after`
(absolute end when absent) when it is `expand`. These are the same historical gap variants used by
the binding's opaque text positions; their token bytes are not copied into authored operation
bytes.

Initial coverage and later enclosure are deliberately distinct. A scalar causally known in the
mark operation's frozen view, including a scalar inserted at an earlier ordinal of the same group,
is covered if and only if its id occurs in `scalarIds`. A causally known scalar that was hidden or
retracted at authoring therefore does not acquire the mark merely because visibility later reveals
it between the anchors. A scalar not known at that cut is covered when its retained historical
position lies in the half-open interval from the derived start anchor through, but not including,
the derived end anchor. Later and concurrent insertion strictly inside that interval is always
covered. Boundary insertion follows the matching affinity bit, and expansion is transitive:
insertion at the outer edge of text already admitted by an expanding edge remains inside that edge.
Every Unicode scalar of one admitted `text.insert` run is tested by this same rule; a run is never
classified from a JavaScript string index.

Assignments and retractions are both interval candidates. For each `(scalar, key)`, the highest-
priority visible enclosing candidate wins. Explicit `null` remains an assigned value; retraction is
the distinct absence candidate. Group visibility hides or reveals the interval candidate without
deleting its anchors. Hiding or retracting text suppresses emission but never deletes boundary
topology or changes initial coverage; revealing that text reapplies the same known-at-author-cut
predicate and historical-interval test. Same-group earlier operations participate by ordinal.
Delivery order, checkpoint/reopen, and source-envelope removal do not affect membership.

Canonical physical packing preserves operation identity, key, value-versus-absence, priority,
paired anchors, both affinity bits, and the initial frozen coverage separately. Initially covered
membership may pack contiguous scalar offsets from one text-insert `OperationId` or another
equivalently source-stable encoding; visible indexes never define stored coverage. The checkpoint
must retain enough author-cut provenance to distinguish a known-but-unselected scalar from a scalar
not known at that cut; it may encode that distinction as explicit initial coverage plus source-stable
causal provenance rather than copying a visible interval. Equal adjacent visible spans from
different mark operations do not coalesce because later visibility can reveal the lower candidate.

The hosted physical index is interval-shaped rather than scalar-shaped. Immutable history leaves
store source-stable scalar-offset ranges and all competing assignment/retraction candidates;
projection leaves store disjoint winning ranges per text-insert operation and key; expanding-gap
leaves store only boundary candidates whose matching edge expands. Each leaf begins with a sorted
route/offset table, so a stable scalar run delivered by the text order index selects one recursive
tree path and decodes only matching framed payloads. Viewports never scan from the beginning of a
mark run, and no Convex row is created per scalar. These state pages and their mark-index root bind
`StateScopeV1` (the lineage key alone), so restoring a retained source revision into a new causal
epoch reuses the exact source pages and root rather than rewriting them under the new epoch.

The existing text-mark semantic fixture is extended in place rather than adding one file per edge
case. Both language subjects must derive, not receive, covered scalar membership for all four
affinity combinations. Cases include concurrent insertion at each boundary, transitive expansion,
strictly interior insertion, same-group earlier insertion by ordinal, assignment versus retraction
priority, explicit `null`, visibility hide/reveal of each candidate, reveal of a causally known but
initially hidden scalar, Unicode scalars, source-free checkpoint reopen, and a later suffix authored
against the normalized state. Empty, duplicate, noncontiguous, hidden-at-authoring,
wrong-container, and out-of-range scalar lists reject atomically. A physical mutant that stores
visible indexes, treats every scalar currently between the anchors as covered, per-scalar facts only,
or coalesces equal adjacent operations must fail checkpoint-byte or future-suffix parity even when
its immediate displayed string matches.

`container.create` mints a nominal typed ref and its typed handle together. It takes no owner path.
The ref's only public properties are its typed `id` and literal `kind`; an inaccessible binding
brand makes a structurally forged object invalid.
The owner operation and canonical value path are derived from exactly one publication of that ref
in the same group. Zero publications, two publications, publication into another field, and a ref
whose declared kind disagrees with its minted kind reject the complete group. Creation, the single
owner publication, and first child edits may share that group. `container.get` is dynamic-only: it
accepts a minted nominal ref and therefore has no caller-supplied `kind` assertion and cannot return
the schema root. It returns `active` with a handle when the unique owner is live, `dormant` when the
container is retained but its owner is inactive, and `null` only when the ref is no longer known to
the local recovery view after its refused creating group was explicitly removed. V1 performs no
active-epoch container collection. A missing retained causal record is an invariant failure, while a
cross-field, cross-epoch, forged, or kind-inconsistent ref rejects rather than returning `null`.

Only a value-bearing contribution publishes ownership. A ref used as the equality selector of
`set.retract` is validated but does not publish or move that ref; creating a container and mentioning
it only as a retraction selector therefore still has zero owner publications and rejects the group.
A freshly created ref may be published as a value exactly once and only in its creating group.
A ref returned by a materialized read may be passed to `container.get` or used in a non-publishing
selector such as `set.retract`, but it cannot be inserted or assigned as a new value in a later
group: that would alias or move an already owned container.

No container-destruction mutation exists. When its one owner becomes inactive, a container is
dormant; later visibility changes may make it live again. V1 does not physically collect that
active-epoch causal state; representation packing may only rewrite it without changing identity or
future visibility behavior.

Owner activity gates the dynamic container as one bounded path check before any descendant read.
An inactive owner therefore makes all child text marks dormant without rewriting, hiding, or
repacking their interval candidates, scalar topology, leaves, or roots. A later visibility change
that revives the owner exposes the same retained child root. Treating owner inactivity as a mutable
eligibility bit copied into every descendant is noncanonical write amplification.

## `group.actor-scoped-visibility`

Visibility assignment is intentionally outside `GroupAuthor`:

```ts
interface GroupVisibility<Scope> {
  id: GroupId<Scope>;
  visible: boolean;
}

interface GroupVisibilitySurface<Scope> {
  get(args: { id: GroupId<Scope> }): Promise<GroupVisibility<Scope> | null>;
  assign(args: { targetGroupId: GroupId<Scope>; visible: boolean }): Promise<{
    id: GroupId<Scope>;
    operationId: OperationId<Scope>;
  }>;
}

interface GroupSurface<Scope> {
  readonly visibility: GroupVisibilitySurface<Scope>;
}
```

`group.visibility.assign` authors a new control group containing exactly one visibility operation.
It cannot be called inside `group.create`, cannot mix with an ordinary operation, cannot target a
control group, and can target only a causally prior ordinary group from the same actor session. The
returned `id` is the new control group's primary identity; `targetGroupId` is foreign.

A durable local writer normally restores that actor and its next counter under the exclusive-writer
invariant, so this primitive remains usable for application-persisted undo history after reload.
Independent concurrent writers have distinct actors and cannot assign one another's visibility.

The actor's highest-priority visibility assignment wins. `false` makes the target group's facts
dormant; `true` makes eligible facts visible again. The primitive does not choose a target and does
not maintain history stacks.

## Operation discriminants

The canonical v1 discriminants use the same noun-plus-verb algebra:

```text
containerCreate
registerAssign
countAdd
setAdd
setRetract
mapAssign
mapRetract
sequenceInsert
sequenceMove
sequenceRetract
textInsert
textRetract
textMarkAssign
textMarkRetract
treeInsert
treeMove
treeRetract
groupVisibilityAssign
```

These are protocol data, not extra public functions. The owner path, frozen author coverage, causal
frontier, operation ordinal, and fingerprints are derived or protocol facts and create no public
verbs.

## Explicit exclusions

The kernel exposes no mutation named `undo`, `redo`, `transact`, `commit`, `abort`, `apply`, `write`,
`update`, `upsert`, `set`, `delete`, `remove`, `clear`, `toggle`, `append`, `prepend`, `splice`,
`replace`, `increment`, `decrement`, `moveBefore`, `moveAfter`, or `reparent`, and no editor, block,
page, tree-reparenting, or document command.

An application composes history policy by retaining successful group `id` values and calling
`group.visibility.assign`. Replace or splice is retract plus insert in one group; append, prepend,
and relative moves are stable-position selection plus insert or move; nested payload changes are
assignments to owned dynamic containers. Those compositions need no alternate kernel semantics.
