# Field binding, reads, and recovery

Status: **normative v1 design contract, manifest-hashed in independently implemented TypeScript
and Rust reference subjects and independently reviewed; unimplemented, unexported, and still gated
on production adapters**.
[`PRIMITIVES.md`](./PRIMITIVES.md)
records the normative v1 mutation algebra. This document closes the obvious shape holes around it, but
its read, position, subscription, and refusal laws remain production-gated. No package entry point
exports this surface.

## Boundary

The kernel begins with an already-authorized
`AuthorizedField<Scope, RootKind, RootValue>`. How a Convex
mutation context or local client proves authorization and acquires that value is an environment
adapter decision. This contract does not invent a public `open` function or `field` namespace.

An authorized field has exactly one schema-typed root, reached as `field.root`. The root is not a
named dynamic container. Its wire address is the single root byte `00`. `field.container` addresses
only dynamic containers through refs minted by `container.create` or returned inside a materialized
CRDT value.

The hidden `Scope` brand denotes one field lineage and one epoch. It appears in types but is never a
constructible public token. Bindings also compare it at runtime. A `GroupAuthor<Scope>` created by
`field.group.create` may author through the root and dynamic handles of that scope only. Cross-field
atomicity is the outer replicated mutation bundle, not a wider CRDT group.

Actor allocation and the next group counter remain internal local-store state. A durable writer
slot is exclusively leased: closing and later reacquiring that same slot restores its actor and
monotonically advancing counter, while another simultaneously open writer slot receives a distinct
actor. Neither the slot nor actor is a binding argument, setter, or exported property; applications
observe only the `GroupId` and `OperationId` returned by ordinary authoring and
`group.visibility.assign`.

## Constructible value currency

TypeScript uses the recursive `CrdtValue<Scope>` union in `PRIMITIVES.md`: `null`, `boolean`,
`string`, exact `bigint`, `number`, copied `ArrayBuffer`, a nominal typed `ContainerRef`, arrays, and
string-keyed objects. Exact count values, deltas, stable-position capture indexes, and locate
results are `bigint`. Scalar offsets and bounded limits are validated safe non-negative `number`
values. Requested page sizes are positive safe integers no greater than 64.

The canonical bytes for every value in this union are exactly those in
[`PRODUCTION-BODY-CODEC.md`](./PRODUCTION-BODY-CODEC.md). That contract already fixes the treatment
of `NaN`, infinities, and signed zero; this binding neither reopens those decisions nor defines a
second value codec. Production authoring remains gated on implementing and validating that specified
codec at the binding boundary.

## Bounded result shape

Every potentially growing read is asynchronous and paginated with the repository-wide shape:

```ts
interface PaginationOpts {
  numItems: number;
  cursor: string | null;
}

interface Page<Item> {
  page: readonly Item[];
  isDone: boolean;
  continueCursor: string;
}
```

`numItems` is a validated positive safe integer, no greater than 64, and an upper bound on returned
logical items. Continuation cursors are binding-owned opaque strings of at most 256 UTF-8 bytes.
Except for the separately specified `change` cursor, a cursor is scoped to one field, epoch,
container, read kind, selector, and materialized snapshot;
using it anywhere else rejects. The binding does not retain a hidden unbounded MVCC snapshot: any
field invalidation makes prior cursors stale, and continuation rejects so the caller can restart
from `cursor: null`. A page never embeds an unbounded nested collection. A single `get` remains
bounded by the accepted value/group limits.

The 64-item ceiling is independent of the exact 262,144-byte canonical encoded-result ceiling per
read page. Before adding an item, the binding encodes the production-codec-shaped return value and
stops when that item would cross the byte ceiling, returning a shorter non-final page and a
continuation cursor. A single legal item always fits because the canonical encoded-value maximum is
196,608 bytes. The meter is derived from the actual encoded return values; a caller-supplied byte
count, item-count-only check, overfull transient page, or write-then-notice implementation is
invalid. Text still counts the 64-item bound in Unicode scalars, splitting a run at a scalar
boundary before applying the byte ceiling.

The v1 materialized reads are:

```ts
interface RegisterEntry<Scope, Value> {
  operationId: OperationId<Scope>;
  value: Value;
}
interface MapEntry<Scope, Value> {
  key: string;
  operationId: OperationId<Scope>;
  value: Value;
}
interface SequenceEntry<Scope, Value> {
  id: ElementId<Scope>;
  positionId: PositionId<Scope, "sequence">;
  value: Value;
}
interface TextScalar<Scope> {
  id: ScalarId<Scope>;
  value: string;
}
interface TextRun<Scope> {
  text: string;
  scalarIds: readonly ScalarId<Scope>[];
}
interface TextMark<Scope> {
  key: string;
  operationId: OperationId<Scope>;
  value: CrdtValue<Scope>;
}
interface TreeEntry<Scope, Value> {
  id: NodeId<Scope>;
  parentNodeId: NodeId<Scope> | null;
  positionId: PositionId<Scope, "tree">;
  value: Value;
}

interface RegisterHandle<Scope, Value extends CrdtValue<Scope>> {
  get(): Promise<RegisterEntry<Scope, Value> | null>;
}

interface CountHandle<Scope> {
  get(): Promise<bigint>;
}

interface SetHandle<Scope, Value extends CrdtValue<Scope>> {
  has(args: { value: Value }): Promise<boolean>;
  list(args: { paginationOpts: PaginationOpts }): Promise<Page<Value>>;
}

interface MapHandle<Scope, Value extends CrdtValue<Scope>> {
  get(args: { key: string }): Promise<MapEntry<Scope, Value> | null>;
  list(args: { paginationOpts: PaginationOpts }): Promise<Page<MapEntry<Scope, Value>>>;
}

interface SequenceHandle<Scope, Value extends CrdtValue<Scope>> {
  get(args: { id: ElementId<Scope> }): Promise<SequenceEntry<Scope, Value> | null>;
  list(args: {
    position?: SequencePosition<Scope>;
    paginationOpts: PaginationOpts;
  }): Promise<Page<SequenceEntry<Scope, Value>>>;
  readonly position: SequencePositionRead<Scope>;
}

interface TextMarkHandle<Scope> {
  get(args: { scalarId: ScalarSelector<Scope>; key: string }): Promise<TextMark<Scope> | null>;
  list(args: {
    scalarId: ScalarSelector<Scope>;
    paginationOpts: PaginationOpts;
  }): Promise<Page<TextMark<Scope>>>;
}

interface TextHandle<Scope> {
  get(args: { id: ScalarId<Scope> }): Promise<TextScalar<Scope> | null>;
  list(args: {
    position?: TextPosition<Scope>;
    paginationOpts: PaginationOpts;
  }): Promise<Page<TextRun<Scope>>>;
  readonly position: TextPositionRead<Scope>;
}

interface TreeHandle<Scope, Value extends CrdtValue<Scope>> {
  get(args: { id: NodeId<Scope> }): Promise<TreeEntry<Scope, Value> | null>;
  list(args: {
    parentNodeId: NodeId<Scope> | null;
    position?: TreePosition<Scope>;
    paginationOpts: PaginationOpts;
  }): Promise<Page<TreeEntry<Scope, Value>>>;
  readonly position: TreePositionRead<Scope>;
}
```

One atomic group may initially target at most 8,192 existing text scalars across its mark
operations; each individual mark operation remains capped at 4,096. A larger pre-existing
selection therefore requires multiple authored groups and is not atomically styled. The binding
does not hide that consequence by chunking one request. A legal mark's expanding historical
boundaries may cover more scalars later as subsequent inserts arrive, so the initial authoring cap
does not cap its eventual materialized interval.

These declarations augment the authoring handle interfaces in [`PRIMITIVES.md`](./PRIMITIVES.md);
they do not replace them. A concrete register, count, set, map, sequence, text, or tree handle has
the complete low-level authoring surface declared there plus direct `get`, `list`, or `has` methods
where applicable and the `position` subresource for ordered kinds. `text.mark` is the one nested
observation surface because a mark is a real subresource that also owns `assign` and `retract`.
There is no `read` namespace or compatibility alias.

For ordered containers, omitted `position` means absolute start. When present, it selects the first
visible item at or to the right of that stable insertion gap. `tree.list` requires
`parentNodeId` and the token's historical parent to match exactly; the explicit parent remains the
direct-child collection selector while the position is its start boundary. The continuation cursor
binds the complete start token, parent selector, and materialized cut, so substituting another token
or parent rejects. Root-to-leaf order-measure traversal locates a mid-document token directly; it
does not consume the visible prefix. The hosted order-topology fixture separately proves bounded
lookup and continuation at one million logical items.

`text.list` is bounded in Unicode scalars, not JavaScript string length. A run may be split at the
page boundary and carries every scalar identity needed to derive an exact `ScalarId`; callers never
infer ids from UTF-16 indexes. Marks are a separate bounded page so a scalar with many mark keys
cannot make a text page unbounded. `tree.list` lists direct children of exactly one parent. There is
no full-text, full-sequence, recursive-tree, or all-descendants result.

Every unordered-container list also has one deterministic physical order; JavaScript `Map`
insertion order and default UTF-16 string sorting are forbidden. `set.list` walks ascending
`(SemanticRouteV1, semanticKey)` for family tag nine, where `semanticKey` is the canonical container
identity followed by `ValueDigestV1[32]`. `map.list` walks the same tuple for family tag ten, where
`semanticKey` is container identity followed by `keyUtf8Length:u32_be || UTF8(key)`. Route ties use
raw semantic-key bytes. `text.mark.list` is scalar-local and walks mark keys by raw UTF-8 bytes
through the scalar-major mark overlay; `MarkKeyV1 = vu32(byteLength) || UTF8(key)` frames storage but
the length prefix does not sort ahead of the key bytes. A continuation cursor binds the exact
container, list kind, scalar selector when present, ordering version, and materialized cut. Reopen
and page boundaries therefore reproduce the same sequence, and substituting a selector rejects as
`cursorSelectorMismatch`.

A mark point/list read resolves the stable scalar through the anchor locator of its independent text
`OrderIndexRootV1`, then follows that order entry's mark-accelerator reference. The accelerator binds
the text order-index and locator roots plus its overlay, visibility, and boundary roots. It never
binds its parent top-level `orderDirectoryRoot`; the top-level directory references the accelerator,
so the canonical root graph is acyclic.

`register.get()` and `count.get()` need no selector, so they use the natural zero-argument read
shape. They are mechanical container reads, not public entity facades.

## Stable position capture and location

`capture` and `locate` convert between a materialized index and a stable causal gap. They do not
author, move, retract, choose a history target, or expose an editor command.

```ts
interface SequencePositionRead<Scope> {
  capture(args: { index: bigint; affinity: PositionAffinity }): Promise<SequencePosition<Scope>>;
  locate(args: { position: SequencePosition<Scope> }): Promise<bigint>;
}

interface TextPositionRead<Scope> {
  capture(args: { index: bigint; affinity: PositionAffinity }): Promise<TextPosition<Scope>>;
  locate(args: { position: TextPosition<Scope> }): Promise<bigint>;
}

interface TreePositionRead<Scope> {
  capture(args: {
    parentNodeId: NodeId<Scope> | null;
    index: bigint;
    affinity: PositionAffinity;
  }): Promise<TreePosition<Scope>>;
  locate(args: { position: TreePosition<Scope> }): Promise<{
    parentNodeId: NodeId<Scope> | null;
    index: bigint;
  }>;
}
```

Valid indexes are exact unsigned `bigint` insertion gaps from zero through the current visible
length, inclusive. The public index and locate result stay exact through the registered u64 order
measure range; bounded `numItems` remains a `number`. Text
indexes count Unicode scalar values, never UTF-16 code units. `affinity` is required and has no
default. `left` captures the visible placement/scalar immediately left of the gap, or the absolute
`start`; `right` captures the visible placement/scalar immediately right of the gap, or the absolute
`end`. In an empty container, left and right capture distinct start and end tokens.

Location traverses the same complete historical placement order used by merge while counting only
currently visible emitted values. `start` is always zero and `end` is always current visible length.
A left anchor resolves after that exact historical anchor: visible emissions strictly before it,
plus one only when that placement/scalar currently emits. A right anchor resolves immediately
before that historical anchor. Content concurrently inserted into the captured gap therefore falls
after a left-affine token and before a right-affine token. A retracted or hidden
element/scalar/node and a losing or cycle-suppressed placement remains a zero-width anchor. A moved
sequence element or tree node does not drag a placement-relative token; its captured placement
remains under its historical parent/location. A hidden parent likewise retains child-anchor order
even though it emits no visible subtree.

The opaque token bytes seal field lineage, epoch, container, kind, and tree parent, so even start/end
tokens retain provenance. Malformed version/variant/width/trailing bytes, wrong kind or surface,
cross-container/field/epoch scope, an unknown or physically collected anchor, an out-of-range scalar,
and a tree placement that never belonged to the encoded parent reject instead of being guessed or
clamped. The binding copies token bytes on return and input.

`collectedAnchor` is only the fail-closed result of physical history being unavailable after an
explicit removal or corruption. It is not a live container state or a materialized-change outcome;
v1 container changes expose only `active | dormant`.

The sealed bytes have one exact codec. They are not the string form of an identity and they carry no
physical local-store key:

```text
PositionTokenV1 =
  UTF8("convex-crdt/position/v1\0") ||
  FieldLineageKeyV1[32] ||
  epoch:u64_be ||
  containerAddress ||
  kind:u8 ||
  treeParent? ||
  affinity:u8 ||
  anchor

containerAddress = 00                         // schema-typed root
                 | 01 || OperationIdV1[25]   // dynamic container

kind       = 04 sequence | 05 text | 06 tree
treeParent = 00 | 01 || NodeIdV1[25]          // root parent | historical parent
affinity   = 00 left | 01 right
anchor     = 00                               // absolute start
           | 01                               // absolute end
           | 02 || PositionIdV1[25]           // sequence/tree historical placement
           | 03 || ScalarIdV1[27]             // text historical scalar
```

The binding derives `FieldLineageKeyV1[32]` from the authenticated field registry; neither the
human-readable address nor the complete lineage preimage appears in the token. The address and fixed identities use
the production codecs without alternate readable labels. Sequence accepts only anchor tags `00`,
`01`, and `02`; text accepts only `00`, `01`, and `03`; tree accepts only `00`, `01`, and `02` and
always carries `treeParent`. Non-tree tokens never carry `treeParent`. A left token may use only
absolute start or a historical anchor; a right token may use only absolute end or a historical
anchor. Thus absolute start/end do not become two spellings for the same affinity. Unknown tags,
zero actors, extra bytes, and a token longer than 160 bytes are invalid before
scope or anchor lookup. The public opaque value owns an immutable copy of these bytes; copying,
structured cloning, closing a handle, or reopening the same replica does not change them.
Its canonical read-only equality/UI key is `cp1_` followed by unpadded base64url of the complete
`PositionTokenV1` bytes. The key is never accepted in place of the opaque token.

`GroupId<Scope>` uses the same copy-owned boundary discipline so an application can durably retain
its own ordinary-group history and later compose undo/redo through `group.visibility.assign`. The
public value wraps, but never exposes or accepts construction of, the internal 24-byte
`GroupIdV1`. Its exact binding token is:

```text
GroupTokenV1 =
  ASCII("CCGI") || 01 ||
  FieldLineageKeyV1[32] ||
  epoch:u64_be ||
  GroupIdV1[24]
```

The token is exactly 69 bytes. Every return and argument boundary copies its bytes. It is the exact
public `{ bytes: ArrayBuffer, key }` wrapper, is structured-cloneable, and may be persisted by the
application, but the package exports no raw-byte constructor, decoder, or identity-list escape
hatch. A reopened writer validates version, width,
field lineage, epoch, nonzero actor, current restored-state membership, and that the target is an
ordinary group before a visibility assignment is authored. Forged and cross-field values reject;
a wrapper retained across `rev.restore` is stale even when the restored state contains the same raw
identity.

Every other returned causal identity uses one exact copy-owned wrapper payload:

```text
CausalIdentityTokenV1 =
  ASCII("CCII") || 01 || identityKind:u8 ||
  FieldLineageKeyV1[32] ||
  epoch:u64_be ||
  rawIdentity:OperationIdV1[25]

identityKind = 01 operation
             | 02 container
             | 03 element
             | 04 node
             | 05 position
```

The payload is exactly 71 bytes and is retained in the public wrapper's copied `bytes` property.
Container kind and sequence/tree position subtype remain part of
the nominal wrapper type and the membership lookup; passing the same raw bytes under another kind
rejects as `wrongIdentityKind`. The canonical read-only key is `ci1_` followed by unpadded base64url
of the complete payload. A scalar selector is the intentionally constructible
`{ operationId, scalarOffset }` pair; returned `ScalarId` values add the binding-derived `key`.
Its copied `bytes` property is `ScalarIdentityTokenV1`, the 71-byte scoped operation payload followed
by the validated `scalarOffset:u16_be`; its key is `cs1_` followed by unpadded base64url of those 73
bytes. An application does not provide or compute either property when it
constructs a selector. `scalarOffset` must also be below the referenced insertion's exact scalar
count. A group's corresponding key is `cg1_` plus unpadded base64url of its 69-byte `GroupTokenV1`;
these prefixes make unlike wrapper kinds unequal even where internal identity bytes coincide.

The wrapper's `key` is the sole public equality and stable UI/Map-key spelling. It remains identical
through structured clone, application persistence, handle close, and same-epoch reopen; comparing
opaque object references is unsupported. The runtime copies sealed payload bytes on both boundaries
and validates lineage, current binding epoch, identity kind, and current materialized-state
membership before use. It exports no constructor, decoder, raw actor/counter view, or function that
accepts `key` as authority. Forging an object or key cannot bypass that validation.

Restore preserves lineage-wide raw operation, element, scalar, node, container, and group
identities in the selected state. A materialized read in the new epoch therefore wraps those raw
identities with the new binding scope after checking membership in the current restored state; it
does not require the source group's authored epoch to equal the new epoch. That fresh wrapper may
be moved, retracted, or dereferenced normally. A wrapper returned before restore remains scoped to
the old epoch and rejects. This gives restore O(1) root reuse without either accepting stale handles
or rewriting every retained identity.

When `insert` or `move` receives a token, authoring resolves it once against the group's frozen
author view, including earlier ordinals, and derives the existing protocol predecessor field:
`afterPositionId` for sequence/tree or `afterScalarId` for text. Position affinity never enters
replicated operation bytes. Reusing one token twice in a group can intentionally resolve differently:
left affinity stays at the left edge of earlier same-group insertions, while right affinity advances
to their right edge.

Text-mark affinity uses these same four gap variants internally without exposing another position
surface. For a frozen nonempty contiguous range, `start: "fixed"` selects the right-historical
anchor at the first selected scalar and `start: "expand"` selects the left-historical anchor at its
visible predecessor, or absolute start. `end: "fixed"` selects the left-historical anchor at the last
selected scalar and `end: "expand"` selects the right-historical anchor at its visible successor, or
absolute end. The mark operation still carries its scalar ids and two affinity bits, not opaque
position-token bytes. At every later read, scalars known in the mark's author view use the frozen
`scalarIds` membership exactly; only scalars unknown at that cut use enclosure by the persistent
historical anchors. Thus revealing a scalar that was hidden or retracted when the mark was authored
does not style it, while a concurrent or later insertion at an expanding edge does, transitively.
Visibility, text retraction, reopen, and normalization may suppress emissions but must not retarget
either anchor or replace author-cut membership with current visible indexes.

This contract requires retention of stable anchor identities. Version one forbids their physical
removal in an active epoch; only explicit epoch/field removal can make them unavailable. A future
protocol that introduces translation or active-epoch collection would need new future-suffix and
token-location fixtures rather than weakening this token contract.

## Materialized changes and status

An authorized field exposes committed materialized changes as a true subresource. There is no
field-wide operation-log subscription and no editor-specific patch API:

```ts
interface ChangedContainer<Scope> {
  kind: ContainerKind;
  ref: AnyContainerRef<Scope> | null;
}

type ChangeOrigin<Scope> =
  | { type: "authoring"; groupId: GroupId<Scope>; groupKind: "ordinary" }
  | {
      type: "authoring";
      groupId: GroupId<Scope>;
      groupKind: "visibility";
      targetGroupId: GroupId<Scope>;
      visible: boolean;
    }
  | { type: "import"; groupId: GroupId<Scope>; groupKind: "ordinary" }
  | {
      type: "import";
      groupId: GroupId<Scope>;
      groupKind: "visibility";
      targetGroupId: GroupId<Scope>;
      visible: boolean;
    }
  | { type: "recovery"; groupId: GroupId<Scope>; action: "refusalRemove" }
  | { type: "restore"; previousEpoch: bigint; epoch: bigint }
  | { type: "baseline" };

interface ChangeBase<Scope> {
  version: bigint;
  isLast: boolean;
  origin: ChangeOrigin<Scope>;
  container: ChangedContainer<Scope>;
  owners: readonly ChangedContainer<Scope>[];
}

type MaterializedChange<Scope> =
  | (ChangeBase<Scope> & { type: "reset" })
  | (ChangeBase<Scope> & {
      type: "register";
      value: RegisterEntry<Scope, CrdtValue<Scope>> | null;
    })
  | (ChangeBase<Scope> & { type: "count"; value: bigint })
  | (ChangeBase<Scope> & { type: "set"; value: CrdtValue<Scope>; present: boolean })
  | (ChangeBase<Scope> & {
      type: "map";
      key: string;
      value: MapEntry<Scope, CrdtValue<Scope>> | null;
    })
  | (ChangeBase<Scope> & {
      type: "sequence";
      left: ElementId<Scope> | null;
      right: ElementId<Scope> | null;
      removed: readonly ElementId<Scope>[];
      values: readonly SequenceEntry<Scope, CrdtValue<Scope>>[];
    })
  | (ChangeBase<Scope> & {
      type: "text";
      left: ScalarId<Scope> | null;
      right: ScalarId<Scope> | null;
      removed: readonly ScalarId<Scope>[];
      values: readonly TextRun<Scope>[];
    })
  | (ChangeBase<Scope> & {
      type: "textMark";
      key: string;
      scalarIds: readonly ScalarId<Scope>[];
      value: TextMark<Scope> | null;
    })
  | (ChangeBase<Scope> & {
      type: "tree";
      nodeId: NodeId<Scope>;
      previous: TreeEntry<Scope, CrdtValue<Scope>> | null;
      value: TreeEntry<Scope, CrdtValue<Scope>> | null;
    })
  | (ChangeBase<Scope> & { type: "container"; state: "active" | "dormant" });

interface ChangeSurface<Scope> {
  list(args: { paginationOpts: PaginationOpts }): Promise<Page<MaterializedChange<Scope>>>;
  subscribe(args: { listener: () => void }): () => void;
}

interface AuthorizedField<
  Scope,
  RootKind extends ContainerKind,
  RootValue extends CrdtValue<Scope>,
> {
  flush(): Promise<void>;
  close(): Promise<void>;
  readonly change: ChangeSurface<Scope>;
  readonly status: {
    get(): FieldStatus;
    subscribe(args: { listener: (status: FieldStatus) => void }): () => void;
  };
  readonly refusal: RefusalSurface<Scope>;
}

interface FieldStatus {
  lifecycle: "ready" | "closed";
  dirty: boolean;
  error: Cause | null;
  refused: number;
}

interface Cause {
  code?: string;
  message: string;
}

type GroupRejectionCode =
  | "identityConflict"
  | "staleEpoch"
  | "limitExceeded"
  | "dependencyRejected"
  | "dependencyExcluded"
  | "invalidGroup"
  | "bundleRejected";

interface Refusal<Scope> {
  id: GroupId<Scope>;
  code: GroupRejectionCode;
  cause: Cause;
}

interface RefusalSurface<Scope> {
  get(args: { id: GroupId<Scope> }): Promise<Refusal<Scope> | null>;
  list(args: { paginationOpts: PaginationOpts }): Promise<Page<Refusal<Scope>>>;
  remove(args: { id: GroupId<Scope> }): Promise<void>;
}
```

`Refusal.code` is the exact closed terminal group disposition registered by
`law:crdt-group-rejections`. It is not a repository `EMBEDDED_ERROR_CODES` value and is independent
of `Cause.code`: `limitExceeded`, `invalidGroup`, and `staleEpoch` remain distinguishable even when
their bounded diagnostic causes carry the same originating application or infrastructure code.
`Cause` is exactly the repository-wide bounded reporting shape: `message` is truncated to 512
characters and `code`, when present, is the originating registered error code. A refusal exposes no
dependency list, settlement row, raw group, or retry token.

`change.subscribe` is a coalescible local notification that committed materialized changes may be
available. The callback carries no payload. `status.subscribe` emits the current local field status
and later changes. Both return an idempotent local unsubscriber. Neither establishes a hosted
subscription, durable watch, polling loop, or parallel hosted job status system. A listener runs
only after the transition it observes is committed locally; a listener throw is isolated and cannot
reject, roll back, or reclassify that authoring, recovery, or lifecycle transition. The two
subscription channels may coalesce independently and define no relative callback order. After
either callback begins, `status.get`, `change.list`, and bounded container reads observe a complete
committed transition, never an intermediate state.

For local authoring on this handle, the `group.create` or `group.visibility.assign` promise resolves
with its durable `GroupId` before `change.subscribe` may invoke a callback for that transition. This
ordering lets an adapter correlate the subsequent `authoring` origin without accepting arbitrary
caller origin metadata. It does not delay atomic journal publication or prevent another observer
from reading already-committed state.

`change.list` reports materialized after-images, never raw authored operations, causal bytes, or
hosted events. Its cursor is scoped to one local replica and field lineage, but deliberately not to
one epoch or ephemeral handle. It survives callback coalescing, suspension, close/reopen, and
restore. A cursor from another replica or lineage, a malformed cursor, or one longer than 256 UTF-8
bytes rejects. A cursor never becomes an authorization capability.

`cursor: null` starts a baseline. The first call captures a finite change high-water `H`, emits a
`reset`, and scans the current projection by stable causal keys rather than visible indexes. That
scan reads the greatest immutable materialized key-version at or below `H`, followed by every
retained change version after `H`. Each materialized key records its immutable `birthVersion`; the
baseline admits only keys whose birth is at or below `H`, so continuous typing cannot extend its
finite key domain. Inserted values carry their complete entry or scalar run, removals carry stable
identities, and tree changes carry both prior and current placement. A repeated baseline cursor
therefore returns byte-identical after-images even while later versions commit.

This is bounded MVCC belonging to the derived journal, not a cursor-owned snapshot. Retention keeps
the greatest floor after-image at or below the oldest retained high-water for every live stable key,
plus every later version required by a retained baseline. A deleted key keeps a tombstone floor
through the same horizon; otherwise deletion during a baseline could resurrect or skip it. Once no
retained baseline may name that high-water, the older key-version or tombstone may be removed in the
same atomic retention transaction. If retention passes `H` before completion, the next page starts
a new baseline instead of pretending a gap was resumed. There is no cursor row, per-cursor pin, or
subscriber-dependent retention.

The change cursor is self-contained and authenticated against accidental or adversarial
construction; the binding persists no cursor row and no hidden snapshot. Its external spelling is
unpadded base64url of `payload || seal`:

```text
payload =
  ASCII("CCCH") || 01 ||
  replicaId[16] ||
  lineageLength:u32_be || lineageHash[32] ||
  phase

phase = 00 || highWaterVersion:u64_be || baselineKey
      | 01 || afterVersion:u64_be || afterOrdinal:u16_be

baselineKey = 00
            | 01 || keyLength:u8 || MaterializedKeyV1[keyLength]

lineageHash = SHA256(
  UTF8("convex-crdt/change-lineage/v1\0") ||
  lineageLength:u32_be || UTF8(fieldLineage)
)

seal = HMAC-SHA256(
  key = localStoreCursorKey[32],
  data = UTF8("convex-crdt/change-cursor-seal/v1\0") || payload
)
```

`replicaId` is the durable random nonzero local-replica identity and
`localStoreCursorKey` is a durable 32-byte local secret created with that replica. Neither is an
application argument. A copied database therefore retains cursor validity; a separately created
replica does not. The lineage length and digest use the repository's ratified SHA-256-plus-length
equality assumption, so the complete lineage need not make an otherwise bounded cursor unbounded.
`MaterializedKeyV1` is at most 64 bytes and is the stable-key ordering tuple used by the local
projection tables: container address, materialized family tag, then the fixed causal identity or
SHA-256-plus-length fingerprint of a variable value/key. Empty, oversized, unknown-phase,
noncanonical base64url, bad-seal, wrong-replica, wrong-lineage, and trailing-byte cursors reject.
The longest valid encoded cursor is below the public 256-byte ceiling.

The journal is a derived local cache, not causal history, and has an exact automatic retention
rule rather than an application acknowledgement API. The transaction publishing version `V`
retains the smallest complete suffix ending at `V` that contains at most 1,024 versions and at most
8 MiB of canonical change bytes; it always retains all of `V`, even when `V` alone reaches the
limit. It then advances the retained floor and removes older complete versions in that same local
transaction. Partial-version retention is invalid. A cursor below the new floor restarts the
finite baseline, so trimming cannot lose collaborative data or leave an adapter permanently behind.
No timer, hosted maintenance job, subscriber count, or public `ack`/`retain` method participates.

Every steady transition receives one monotonically increasing local `version`. All items in that
version have the same `origin`; only the canonically final item has `isLast: true`. Canonical order is
owner path, container address, change type, and stable selector. Repeating an earlier cursor repeats
the same retained after-images and is idempotent. A transition that loses without changing the
materialized view emits no item. If an exact delta would exceed either 256 logical change items or
256 KiB of encoded change data, the journal stores a scoped `reset` for the affected container and
owners rather than rejecting the valid CRDT group. Page limits remain 64 logical items plus the
separate encoded-result byte ceiling.

The overflow meter is derived, never caller supplied. It is the exact byte length of the canonical
change item encoded from its committed after-image: fixed tags and integers use the widths above;
identities, addresses, strings, values, and length prefixes reuse the production body codec; owner
paths encode `u8 count` followed by root/dynamic address plus kind for each entry; lists encode
canonical `vu32` counts and their ordered elements. The 256-item and 262,144-byte tests are applied
to the complete version before any journal row is written. Crossing either limit replaces every
item for each affected container with one canonically ordered `reset` for that container and owner
path in the same version. It never splits one logical version, silently truncates, or changes the
accepted CRDT settlement.

The canonical change-item bytes are exactly `ChangeItemV1`. Tags follow each union's declaration
order in this document; a single-variant discriminant — an `ordinary`/`visibility` group kind, the
`refusalRemove` recovery action — is carried by the variant tag and adds no byte:

```text
ChangeItemV1 =
  changeType:u8 ||
  version:u64_be ||
  isLast:u8 ||
  ChangeOriginV1 ||
  ChangedContainerV1 ||                              // the changed container
  ownerCount:u8 || ChangedContainerV1[ownerCount] || // root through immediate parent
  payload

ChangedContainerV1 = address || kind:u8
address            = 00 | 01 || creatorOperationId:OperationIdV1[25]
kind               = 00 register | 01 count | 02 set | 03 map | 04 sequence | 05 text | 06 tree

ChangeOriginV1 =
    00 || groupId:GroupIdV1[24]                                    // authoring, ordinary
  | 01 || groupId[24] || targetGroupId:GroupIdV1[24] || visible:u8 // authoring, visibility
  | 02 || groupId[24]                                              // import, ordinary
  | 03 || groupId[24] || targetGroupId[24] || visible:u8           // import, visibility
  | 04 || groupId[24]                                              // recovery, refusalRemove
  | 05 || previousEpoch:u64_be || epoch:u64_be                     // restore
  | 06                                                             // baseline

payload by changeType:
  00 reset      (none)
  01 register   nullable(RegisterEntryV1)
  02 count      ExactCount        // sign:u8 || magnitudeLength:vu32 || minimalMagnitude
  03 set        Value || present:u8
  04 map        key:String || nullable(MapEntryV1)
  05 sequence   nullable(left:ElementIdV1[25]) || nullable(right:ElementIdV1[25]) ||
                removed:vu32 || ElementIdV1[25]* || values:vu32 || SequenceEntryV1*
  06 text       nullable(left:ScalarIdV1[27]) || nullable(right:ScalarIdV1[27]) ||
                removed:vu32 || ScalarIdV1[27]* || values:vu32 || TextRunV1*
  07 textMark   key:String || scalarIds:vu32 || ScalarIdV1[27]* || nullable(TextMarkV1)
  08 tree       nodeId:NodeIdV1[25] || nullable(previous:TreeEntryV1) || nullable(value:TreeEntryV1)
  09 container  state:u8            // 00 active | 01 dormant

RegisterEntryV1 = operationId:OperationIdV1[25] || Value
MapEntryV1      = key:String || operationId[25] || Value
SequenceEntryV1 = id:ElementIdV1[25] || positionId:PositionIdV1[25] || Value
TextRunV1       = text:String || scalarIds:vu32 || ScalarIdV1[27]*
TextMarkV1      = key:String || operationId[25] || Value
TreeEntryV1     = id:NodeIdV1[25] || nullable(parentNodeId:NodeIdV1[25]) ||
                  positionId:PositionIdV1[25] || Value
```

`String`, `Value`, `vu32`, `00`/`01 || …` nullable framing, canonical booleans, and the raw
fixed-width identities are exactly the production body codec's; one encoded value keeps its
196,608-byte canonical maximum and 16-level nesting bound, and a container-ref value encodes its
creating operation id alone. A count change carries the registered materialized `ExactCount`, never
the 32-byte authored-delta descriptor, because a materialized count is an exact unbounded sum. An
entry encodes every declared field in declaration order, including a key that repeats the change's
own selector. Lists encode their after-images' canonical order; a text run's `scalarIds` count
equals its Unicode scalar count, so an astral scalar contributes its UTF-8 bytes and exactly one
scalar id. The golden vectors in `binding/behavior.json#change.itemEncoding` fix these bytes for
every change type, including an astral-plane string and a 65-entry owner path at the depth-64
dynamic bound.

`owners` is the immutable canonical owner-publication path from the root through the changed container's immediate parent;
it excludes `container` itself. The root is `{ ref: null, kind: RootKind }`. This makes replacement
of a dynamic reference, a change in a grandchild, and restore invalidation bounded without forcing
an adapter to walk the document. Dynamic owner depth is separately bounded at 64; tree depth is
topology inside a tree container and does not consume that owner-path budget.

This is a low-level cache/editor binding primitive, not a ProseMirror, BlockNote, Quill, undo, or
editor-command API. An adapter may translate the stable after-images into its editor's transaction
model and suppress feedback by `origin`; it never receives merge authority.

`field.flush()` is only a local durability fence: it resolves once every authored group observed
before the call is committed to local storage, and does not wait for a remote settlement. A local
write failure is published through `status.error` and rejects the flush whose fence encountered it;
a later flush retries local durability rather than treating the prior rejection as a remote verdict.
`field.close()` attempts that local flush and always detaches listeners and authorization
observation and transitions the handle to `closed`. If the durability fence fails, `close` rejects
with that failure only after publishing the closed lifecycle and detaching; `dirty`, `error`, and
refusal recovery remain durable for a newly authorized handle. The failed handle never returns to
`ready`, and no forced-detach escape hatch is needed. Close does not discard durable recovery state
or wait for the network. `close` is idempotent. After it settles, `status.get` remains readable and a
new `status.subscribe` listener may observe `closed`; every authoring method, container or
materialized read, position operation, refusal operation, `change.list`, `change.subscribe`, and
`flush` rejects use of that closed handle. Status observation is the sole post-close exception.

The four status facts are orthogonal. `lifecycle` reports only whether this local handle can still
be used. `dirty` means at least one locally accepted authored group awaits an authoritative
settlement. A non-null `error` means at least one retained group has no terminal verdict; the cause
is the first current transient failure. The binding retains exact authored groups and automatically
reoffers them under their original identities when the authorized field is writable again. There
is no public raw-byte export/import or `apply`/`reapply` function. `refused` is the count of
terminally refused groups in the local recovery view. Refusal and transient error may coexist, and
closing the local handle changes only `lifecycle`; it does not erase the other three durable facts.
Replication's connection disposition remains on the existing independent connection lifecycle and
is not folded into this field status.

When `refused` is nonzero, at least one terminally refused group remains in the local recovery view. Before
that status is exposed, every retained local descendant is terminally cascade-classified from the
outer bundle settlement; none remains dirty or eligible for automatic reoffer. The current bounded
reads continue to expose that local authored state. New authoring is blocked because a new group's
frozen author cut would otherwise depend on state the host has terminally rejected and could never
be an exact valid reoffer. `refusal.get` and `refusal.list` report metadata, not
raw causal payload. An application may inspect/export the materialized state through the same
bounded container reads. `refusal.remove` is the sole explicit recovery action: it discards exactly
that refused local group and recomputes the materialized field. It refuses while another retained
refusal causally depends on the target, forcing reverse-causal removal and preventing a stranded
descendant. It never authors a group, retries bytes, or removes hosted data. A bare/transient error
cannot be removed as a refusal.

`refusal.list` has one deterministic recovery order: a descendant appears before every refusal it
depends on, and causally incomparable eligible refusals are ordered by descending canonical
`GroupId` bytes. Reading pages from the front therefore discovers removable candidates without a
second blocker API. `refusal.remove` still revalidates retained causal dependents atomically, because the list is
advisory and another local observer may have changed recovery state.

This consequence is unconditional: any retained refusal makes the whole field non-authorable until
generic `refusal.remove` has discarded every refusal in reverse-causal order. An application that
offers authoring must therefore also surface the generic refusal inspection and discard path; it
cannot hide recovery behind a type-specific editor command or leave the field permanently blocked.

The terminal settlement and `ConvexError` classification in the repository lexicon decides whether
a failure enters `refused`; an unknown failure enters `error` and preserves authored state. This
contract does not invent new hosted settlement states or error codes.

## Acceptance fixtures

The test-only TypeScript surface checks nominal scope/kind behavior, same-kind container provenance,
dynamic-ref publication, result names, hard page/cursor bounds, cursor scope and invalidation,
post-close refusal, listener isolation, orthogonal status shapes, reverse-causal refusal order, and
banned method names. Its recovery transitions use a package-private injection helper rather than a
production field method. The manifest-hashed `binding/behavior.json` v4 fixture drives separate
package-private TypeScript and Rust subjects. It consumes accepted full and prefix merge
observations rather than defining another merge algebra. The fixture covers the exact return fields
of register, count, set, map, sequence, text, text-mark, and tree reads; dynamic-container
active/dormant/unknown results; page continuation; stable-position navigation through hidden
groups and retracted/losing anchors; hidden tree parents; runtime provenance; reopen; cursor
scope/snapshot/byte bounds; immediate status observation; listener isolation and detachment; local
flush/close failure and retry; exact transient reoffer; terminal refusal cascade; simultaneous
numeric `refused`, dirty, error, and lifecycle facts; retained materialized refused state;
`refusal.get`, including its closed group disposition distinct from diagnostic cause; reverse-causal
removal and recomputation; close-time durability failure with unconditional detachment and retained
recovery; and post-close refusal. V4 retains every v3 correction and adds the stable-position and
materialized-change contract below. The subjects are reference oracles, not production
implementations, and no package entrypoint exports them.

The v4 sections stay in that same fixture and drive the same two independent subjects. Their
actions author/import ordinary and visibility groups, remove refusals, restore, close/reopen,
subscribe/unsubscribe, advance retention, and request change pages; it never supplies a derived
change list or meter as input. Required cases prove:

- a multi-page baseline concurrent with continuous writes terminates and, after retained versions,
  equals a direct materialized read;
- replaying any retained cursor repeats byte-identical idempotent after-images, while a cursor below
  the retention floor begins a new baseline;
- missed and coalesced callbacks, no active subscriber, suspension, and close/reopen lose no
  resumable version;
- ordinary/visibility authoring, ordinary/visibility import, refusal removal, restore, and baseline
  use their exact distinct origins without feeding a materialization back into authoring;
- register, count, set, map, sequence insert/move/retract, text insert/retract, mark assignment and
  retraction, tree insert/move/retract, and container activation/deactivation carry the exact
  state-setting payload above;
- one version containing text plus marks has one canonical `isLast`; materially losing register,
  placement, or mark candidates emit no item;
- replacing a dynamic ref and changing a grandchild report the complete root-to-parent owner path;
  owner depth 64 succeeds and depth 65 atomically returns `limitExceeded`;
- every empty/nonempty sequence, text, and tree gap captures both affinities; start/end remain fixed
  under prepend/append; concurrent same-gap inserts separate left/right tokens; hidden, retracted,
  moved, losing, and cycle-suppressed anchors remain at historical rank across checkpoint/reopen;
  same-token-twice authoring derives the expected ordinal-sensitive wire predecessor;
- item or byte overflow emits a scoped reset without refusing or splitting the authored group; and
- malformed, oversized, cross-replica, and cross-lineage cursors reject, listeners detach on close,
  and the 64-item page limit plus encoded-byte budget are enforced.

The position cases also round-trip exact token bytes and reject malformed version/kind/variant,
trailing bytes, invalid capture affinity/index, cross-scope tokens, out-of-range scalars, unknown or
collected anchors, and tree anchors under the wrong historical parent. Local authoring cases prove
its result promise settles before the matching change callback.

A small independent cache model consumes only emitted pages and must equal each subject's direct
materialized view after every completed version. Comparing a subject's change output only with its
own internal state is not an independent oracle.

The focused fixture lanes execute the manifest-hashed behavior contract independently in TypeScript
and Rust and have passed independent contract review. That establishes the normative design
contract only: production local-store/runtime adapters remain absent.

A separate manifest-hashed `binding/writer-identity.json` v3 fixture drives independent lowest-level
TypeScript and Rust reference subjects. It begins counters at zero and covers exclusive process-local
leases, same-actor crash/reopen, concurrent-actor isolation, actor-scoped visibility, bounded zero
entropy, terminal `u64` exhaustion, every writer-create/reserve/publish commit boundary, exact
unresolved-envelope recovery, copied-state duplicate/conflict classification, full eviction, and
partial corruption. V3 adds checksummed versioned raw writer records, exact sixteen-draw entropy,
durable exhaustion and restore transitions, deterministic reacquisition of multiple internal writer
records, occupied-identity refusal, and strict causal-prior visibility. The opaque handle is the only
test operation that identifies a writer; actor
bytes, a writer slot name, the next counter, and record mutation are not binding arguments or
production exports. Test-only entropy and exhaustion injection exist solely to make the failure paths
deterministic. This fixture proves the reference contract only. The production durable-writer gate
remains open until an actual EmbeddedStore adapter passes the same behaviors at its transaction and
crash boundaries.

Production acceptance still requires:

1. one independently implemented production value codec before numeric edge cases or body bytes
   become public contract; and
2. production local-store adapters that pass the manifest-hashed v4 binding behavior without
   weakening its bounded MVCC, position, change, or recovery rules; and
3. environment-specific Convex and client authorization adapters, named from the architecture that
   actually supplies them rather than from this kernel draft.

The design contract is closed. Until those implementation gates pass, the package root remains
unchanged and exposes no runtime handle.
