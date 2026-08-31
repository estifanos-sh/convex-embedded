# Test-only v1 authoring model

The replicated protocol defines groups and operations, but applications should not construct their
causal metadata by hand. This document specifies the test subject that compiles one internal local
intent transaction into exactly one protocol group. The executable subject lives only under
`packages/convex-crdt/tests/support/`. Its `register`, `epoch`, identity fields, retraction calls,
`treeInsert`, and `groupVisibilityAssign` vocabulary matches the protocol and selected public
contract. Its internal `begin`/`commit`/`abort`, cursor, `undo`, and `redo` test helpers are not
production exports or aliases for [`PRIMITIVES.md`](./PRIMITIVES.md).

The subject exercises primitive container operations, stable position capture and ranges, one atomic
group boundary, and a device-local history policy. The public core instead exposes
`group.create`, the six registered causal verbs, and separate `group.actor-scoped-visibility`
assignment. Product-level blocks, pages, rich-text commands, editor selections, schemas, and
Notion-like objects remain compositions above it.

## Actor session and counter reservation

One authoring subject owns one `(epoch, actor-session)` pair and one durable unsigned group
counter. Starting a transaction reserves the current counter and durably advances `nextCounter`
before any operation is assembled. Commit uses the reservation; abort, validation refusal, process
termination, and an abandoned transaction leave a permanent gap. A counter is never reused.

All operations in the committed group use the reserved counter and consecutive ordinals beginning
at zero. Ordinals do not consume group counters. A group with zero operations is refused and its
reserved counter remains a gap.

A visibility control authored by the test history helper reserves a group counter in exactly the
same way. It is a one-operation group and participates in the actor's causal chain, but is not itself
pushed onto that helper's history stack. Production exposes this sole-operation boundary as
`group.visibility.assign`, not as undo or redo.

## Frontier and author-view capture

Transaction start atomically captures:

1. the current causal frontier, represented as the sorted antichain of maximal known group ids;
2. the complete causal closure reachable from that frontier;
3. the stable materialized identities needed by primitive positions, implicit retraction coverage,
   text ranges, and tree validation.

In this readable authoring oracle, the committed group's `dependencyGroupIds` are exactly that
captured frontier. A remote group ingested after transaction start is concurrent with the authored
group: it cannot be added retroactively or change the transaction's author view. Because each prior
local group is either a frontier member or an ancestor of one, the captured cut causally chains every
committed group after its actor predecessor even when a remote descendant is the current head.

The readable dependency labels use ascending UTF-8 group-id order. A production author instead
commits the one canonical sparse `authorContextRoot` derived from the same frozen cut; no dependency
array enters `CGRP/v1`. Arrival order and local map iteration order enter neither representation.

## Atomic group boundary

All primitive calls between transaction start and commit form one group, including calls that touch
different containers. Commit publishes the complete group once. An invalid later call poisons the
transaction: no earlier operation is published, no undo entry is created, and the reserved counter
remains a gap. The layer never recovers by splitting, reordering, or partially committing calls.

The layer may enforce the shared resource limits before commit. A limit refusal has the same atomic
rollback and permanent-counter-gap behavior.

## Stable test cursor and public position resolution

The existing test authoring subject uses a left-affine internal cursor:
`{ containerId, afterPositionId }` for sequence, the same plus `parentNodeId` for tree, and
`{ containerId, afterScalarId }` for text. Its anchor is the visible identity immediately left of the
requested frozen-view gap, or `null` at the head. That private fixture notation proves the current
operation wire fields; it is not the complete public position token.

The public binding token in `PRIMITIVES.md` is opaque and explicitly left- or right-affine, with
distinct absolute start/end variants. An index is consulted only by `position.capture`. When a
later public `insert` or `move` consumes that token, the authoring layer resolves it exactly once
against the group's frozen author view, including earlier ordinals, and derives the canonical
`afterPositionId` or `afterScalarId`. Affinity and the token envelope never enter replicated group
bytes. Remote changes after group capture cannot retarget the derived predecessor.

Start derives the null predecessor; end derives the last historical predecessor at that author cut;
a left anchor derives itself; and a right anchor derives the historical predecessor immediately
before it. Losing, hidden, retracted, and cycle-suppressed placements remain legal zero-width
anchors. Reusing the same token twice in one group resolves twice against the ordinal-extended
frozen view, so a right-affine token advances past the earlier insertion while a left-affine token
stays on its left edge.

Sequence insert creates an element whose id is its operation id. Tree insert creates a node whose id
is its operation id. Sequence/tree move creates a new position whose protocol placement token is its
operation id.

## Implicit observed retraction authoring

`setRetract(containerId, value)` and `mapRetract(containerId, key)` carry no contribution ids. Their
exact coverage is derived once from the complete causal closure of the committed group's dependency
frontier plus earlier ordinals in the same atomic group. Coverage contains every matching
contribution active at that author cut. For a map this includes active losing assignments, not only
the displayed winner. The engine retains this derived dot set internally so later visibility
assignment, delivery, or checkpoint installation cannot recompute it from current state.

The public authoring layer cannot offer selective-tag retraction as the same primitive. An unseen
concurrent contribution is absent from the frozen author view and therefore survives by add-wins
semantics.

## Text ranges and marks

Text cursors and half-open ranges are captured over Unicode scalar identities, never UTF-16 code
units. A range `[start, end)` stores the exact visible scalar ids in that interval. Text and mark
retraction copy that stable id list verbatim, so later concurrent text does not shift the target.

A mark range is nonempty, duplicate-free, and contiguous in the frozen historical scalar order.
The author supplies independent `start` and `end` affinity, each exactly `fixed` or `expand`; the
authoring layer never consults a mark-key default. The captured range retains paired zero-width
boundary anchors as well as its scalar ids. Interior insertions are included. An insertion exactly
at a boundary is included only when that boundary expands, and an included boundary insertion
extends that boundary transitively. Later visibility changes do not recapture either anchor.

Explicit `null` remains a mark value; mark retraction is a distinct interval candidate with its own
affinity. Multiple text or mark operations may share one atomic group and receive consecutive
ordinals. Physical checkpoint packing may encode candidates as scalar-id intervals, but it cannot
coalesce distinct source operations or turn the frozen range into a visible-index interval.

## Tree authoring refusal

Before appending a test `treeInsert` or `treeMove`, the authoring layer applies all earlier tree
operations in the same transaction to the frozen resolved parent map. It refuses self-parenting and
any move under a currently known descendant. The refusal poisons the whole transaction and consumes
its reserved counter.

This check rejects only a causally known cycle. Independently valid concurrent moves can still merge
into a cycle, which the replicated tree resolves through deterministic placement fallback. The
authoring layer must not predict or reject unseen concurrent work.

## Device-local test history policy

Only a successfully committed ordinary local group is pushed onto the test helper's undo stack. Its
undo helper pops that target, authors `groupVisibilityAssign(groupId, false)`, and pushes the target
onto redo. Its redo helper authors the same operation with `true` and returns the target to undo. The
public core exposes only `group.visibility.assign`.

A successfully committed new ordinary group clears the redo stack. Aborting or refusing a
transaction does not clear redo because no new ordinary group exists. Visibility-control groups do
not become undo targets, and remote groups never enter either local stack.

The stacks are device-local test policy, not replicated CRDT containers and not a binding
requirement. Their visibility groups are durable protocol traffic once authored. Applications may
compose the same policy from returned ordinary group `id` values, but the core exposes no history
function.

## Persistence and boundedness

The actor session, next counter, open reservation outcome, and local stack state must survive a
device reopen. The test subject models this as durable state; a production binding may use its local
store transaction.

Frontier reduction, author-view reads, test observed retraction coverage derivation, text range materialization,
and tree ancestor checks remain subject to [`limits.json`](./limits.json). A hosted Convex mutation
validates and imports the already-authored bounded group; it does not recreate positions, coverage,
ranges, or application history policy on the server. No authoring event starts compaction, revision
creation, scheduling, or garbage collection.
