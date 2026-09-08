# Convex CRDT semantic contract, version 1

This directory is the language-neutral contract for `convex-crdt`. Rust, TypeScript, and future
implementations must consume the same cases through independent decoders. The fixtures describe
logical observations only; storage rows, shards, tombstone encodings, checkpoints, and indexes are
not protocol surface.

The independently implemented decoders plus each manifest-listed valid/invalid case are
authoritative for the law that case names. The finite corpus is not exhaustive proof of every
operation-content interaction: at the current reviewed baseline its merge cases contain 32
scenarios, 103 groups, and 145 operations, with no scenario larger than five groups. Schedule
exhaustion proves delivery-order independence for those programs; it does not replace randomized
differential generation of new programs. There is no decorative JSON Schema: a third validator that
is not exercised by both language lanes would create another protocol dialect rather than
additional safety.

The suite is executable before the production merge engine exists. A deliberately slow test-only
oracle evaluates every case. Stateful transitions run through a `ConformanceSubject`, which future
Rust and TypeScript engines must implement without changing the cases. No normative test is skipped
or ignored. [The implementation gate](./IMPLEMENTATION-GATE.md) lists the remaining requirements.
[`REPLAY-BUNDLE.md`](./REPLAY-BUNDLE.md) records the accepted causally complete bundle-admission
design: the local outbox orders unacknowledged work and Convex stores no pending causal state. The
manifest-listed `hosted/durability.json` and `hosted/transaction.json` fixtures execute its
language-neutral state machine independently in TypeScript and Rust; real local-store and Convex
transaction integration remains gated. The
[current-system audit](./CURRENT-SYSTEM-AUDIT.md) traces the Loro/Wasm validation transaction as it was,
artifact roles, recent architectural direction, and scale mismatches. The
[registered law amendments](./LAW-AMENDMENTS.md) explain the identity, replay-member, settlement,
lineage, actor-binding, removal, and rejection laws already carried by `AGENTS.md`. `AGENTS.md` is
normative; the explanatory amendments note and the quarantined research implementation are not
independent sources of law.
The executable [`research/`](./research/README.md) replay model is explicitly quarantined: its tests
check internal consistency only and cannot satisfy any real Convex implementation gate.
[`PRIMITIVES.md`](./PRIMITIVES.md) fixes the selected low-level public authoring vocabulary and exact
mutation signatures for the custom engine; those handles are not exported yet.
[`BINDING.md`](./BINDING.md) records the reviewed normative v1 contract for the one-root field
binding, bounded reads, stable-position navigation, local materialized changes, lifecycle, and refusal
recovery. The manifest-hashed `binding/` corpus is consumed by independent package-private Rust and
TypeScript behavior subjects and has passed independent contract review. Its names are reserved by the lexicon, but
it is not implemented or exported production API. The readable `CCRD/v1`
corpus, both reference implementations, and the test authoring model use the same nouns, identity
fields, and operation discriminants.
[`IDENTITY.md`](./IDENTITY.md) separately fixes the production identity widths, public/binary seam,
retry fingerprint, logical outer owner, and provisional inserted-field lineage. The readable actor
and id spellings below remain test-codec vocabulary; they are not silently converted to production
identity bytes.

## Identity and order

- An actor is an opaque non-empty string without `:`, with bytewise UTF-8 ordering.
- An operation id is `(actor, counter, ordinal)`. Counters and deltas are canonical decimal strings
  because JavaScript numbers cannot represent the protocol's integer domain.
- A group id is `(actor, counter)`. One group is the atomic, idempotent unit of delivery and the
  target of `group.actor-scoped-visibility` assignment.
  Re-delivery of the same accepted canonical group bytes is a no-op; the same id with different
  accepted canonical bytes is an identity conflict. The exact test-only byte contract and vectors
  are defined in [`CODEC.md`](./CODEC.md). [`PRODUCTION-CODEC.md`](./PRODUCTION-CODEC.md) separately
  ratifies the durable `CGRP/v1` prelude and container-address encoding, while
  [`PRODUCTION-BODY-CODEC.md`](./PRODUCTION-BODY-CODEC.md) specifies the complete body and bundle
  byte contract.
  Production runtime codecs, push framing, and decoded-byte admission remain gated.
- In the readable `CCRD/v1` corpus, dependency group ids are test notation for the authored causal
  cut. Production `CGRP/v1` carries exactly one opaque, lineage-and-epoch-bound
  `authorContextRoot` and no dependency array. That root must already be known or be derived by an
  earlier official member of the same atomic bundle. Arrival order is not causal order.
- Priority is the tuple `(causalHeight, actor UTF-8 bytes, counter, ordinal)`. `causalHeight` is one
  plus the greatest terminal height in the resolved authored context, or zero for the empty
  context. This is a total order; never
  compose a partial causal comparison with an unrelated id comparison.

Rejected groups consume their group counter. Counters may have gaps and are never reused. Operations
within one group use ordinals and do not consume additional group counters.

## Values and containers

Values use a closed tagged encoding. Integers are exact signed mathematical integers. Floats carry
lowercase IEEE-754 binary64 bits; all NaNs use `7ff8000000000000`, and positive and negative zero
remain distinct. Object keys are unique and sorted by UTF-8 bytes. Bytes are canonical padded
base64. Strings are exact UTF-8 with no Unicode normalization.

The primitive containers are `register`, `count`, `set`, `map`, `sequence`, `text`, and `tree`:

- `register`: last-priority assignment.
- `count`: exact commutative integer addition.
- `set`: implicit observed retraction, add-wins for unseen concurrent adds. Retraction coverage is
  the exact active matching dot set at the author's causal cut and is not carried on the wire.
- `map`: implicit observed retraction per key, add-wins for unseen concurrent assignments; every active
  assignment at the author cut is covered, while the highest-priority
  surviving assignment is observed.
- `sequence`: stable element ids and stable placement ids. Insert and move create placements;
  retract hides an element and move never resurrects it. Losing and hidden placements remain valid
  anchors.
- `text`: a sequence of Unicode scalar identities `(insert operation id, scalar offset)`, plus
  observed scalar retraction and per-key marks. A mark is a highest-priority register per
  `(scalar identity, key)`; assign stores its canonical value (including explicit null), while
  retract stores absence. The oracle may expand runs; production need not.
- `tree`: stable node and placement ids. Move never resurrects. Retracting a node hides descendants
  that remain below it, while a concurrently moved descendant can survive outside it. For selected
  parent edges, repeatedly suppress the lowest-priority edge in every cycle and fall back to that
  node's next placement, with an implicit root placement last.

Containers compose through two low-level forms. `containerCreate` creates a dynamic container whose
id is exactly that operation's id and whose kind is immutable. A typed `container` value must occur
exactly once in a value-bearing contribution in the same atomic group, and every such value must
have exactly one matching creation. Production bytes carry no caller-declared owner: admission
derives the unique owner operation and canonical path by walking the decoded group. The readable
fixture codec records that operation and path only as an explicit witness for the test oracle. The owner contribution
belongs to a root or another live dynamic container, so ownership forms a forest rather than an
arbitrary shared mutable graph. Creation, owner publication, and first edits can share one group by
placing creation before edits; the owner operation itself may follow the creation. Hiding or
superseding the owner makes the child dormant. Operations structurally requiring it remain retained,
and later visibility assignment or owner restoration makes them visible again. There is no
container-retraction operation and no active-epoch GC horizon in v1. Dormant children remain
normalized causal state until the application explicitly removes the superseded epoch or detached
field that owns them.

Sequence and tree sibling order is the deterministic traversal of position ids. A position's
`afterPositionId` names an older position under the same `parentNodeId` (or is `null` for the head).
Concurrent positions at the same gap are ordered by descending priority, so inserting at a cursor
precedes the content that formerly followed that cursor. A winning visible position emits its
element or node; all positions continue to anchor later work.

Cycle fallback roots without a surviving placement follow all explicitly placed roots and are
ordered by ascending UTF-8 node id. All suppressed and losing placements are still traversed as
anchors even though they do not emit their node.

## `group.actor-scoped-visibility`

`groupVisibilityAssign` targets an ordinary authored group, never another visibility group. The
target must causally precede the control and belong to the same actor session.
Highest-priority control wins; `visible: false` makes the target dormant and `visible: true` makes it
eligible again. Hidden work remains dormant, not destroyed, and can become visible again. Foreign
causal descendants stay active unless they structurally reference an identity contributed only by
the hidden group; that structurally unresolved work is dormant until the identity returns.

An application can compose undo/redo policy from successful ordinary group `id` values and
`group.visibility.assign`; the core exposes no `undo` or `redo` function and maintains no history
stack. Every visibility assignment is replicated durable traffic in its own sole-operation control
group. A durable local writer normally resumes its actor and next counter after reload under the
exclusive-writer invariant, so its prior ordinary groups remain legal visibility targets. The
application must persist the group-id history it wants to present as undo/redo. A genuinely
independent concurrent writer has another actor and cannot control the first writer's groups.

[`AUTHORING.md`](./AUTHORING.md) fixes the test-only client compilation contract for causal-frontier
capture, permanent counter gaps, atomic groups, stable positions and ranges, frozen retraction
coverage, known-cycle refusal, and its device-local test history policy. Its internal transaction,
cursor, and history helpers are not production exports or a high-level document/editor API.

## Atomicity and epochs

A group may span containers and becomes visible atomically. An unknown author-context root, absent
referenced contributor, or malformed operation exposes none of it. Unseen work authored for an old epoch settles `staleEpoch` and is
never silently reinterpreted.

Checkpoint, retention-root, permanent visibility-fact retention, revision, restore, stale-retry,
stable-anchor-token, and logical base-fold future-suffix behavior are normative **test semantics** in
the manifest-listed [maintenance transitions](./maintenance/README.md). Their strict decoder
and stateful subject do not make the command vocabulary public API and do not authorize a production
active-epoch collector. The test fold retains complete causal groups in a baseline map,
so it does not prove a normalized compact checkpoint or safe removal of covered causal payloads.
V1 forbids destructive active-epoch removal; production checkpoint packing and explicit
superseded-epoch/detached-field removal remain implementation work recorded in the gate.
