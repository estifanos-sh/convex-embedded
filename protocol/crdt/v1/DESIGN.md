# Convex-native CRDT design

This note records the architectural conclusion behind the v1 semantic corpus. It is not a public
API reference and does not relax the production implementation gate.

## Decision

Build a small, opinionated CRDT kernel around the operations this project can store, validate, and
materialize efficiently in Convex. Do not fork Loro and progressively expose its API, and do not
copy optional features when an application asks for them. The difficult contract is the shared
causal algebra, identity, retention, and restore behavior; every binding and convenience API must be
derived from that contract.

The hosted implementation can be pure TypeScript. Convex does not require WebAssembly to decode a
canonical group, settle dependencies, validate an authorized intent, update bounded indexes, or
materialize a checkpoint. Rust remains valuable for the native/browser storage engine, but the Rust
and TypeScript subjects must be independent implementations consuming identical bytes and fixtures.
A client-supplied projection is never trusted merely because the hosted implementation is JS.

## Primitive surface

The selected public container set is `register`, `count`, `set`, `map`, `sequence`, `text`, and
`tree`; it is a reviewed design contract but is not exported yet. Dynamic containers compose those
types through an owned container reference. An
operation group is the authored CRDT unit, but the complete application-mutation bundle is the
hosted atomic publication unit: every group across every field commits or refuses with the
mutation's ordinary writes, schedules, files, revisions, and result.

The complete mutation vocabulary stays mechanical:

- register `assign` and exact count `add`;
- set `add`/`retract` and map `assign`/`retract`, with frozen author-cut retraction coverage;
- sequence `insert`/`move`/`retract` with stable element and position identities;
- Unicode-scalar text `insert`/`retract` plus interval-packed mark `assign`/`retract` with independent
  fixed/expanding start and end affinity;
- tree `insert`/`move`/`retract` with stable node and position identities;
- dynamic container `create`, whose exactly one owner publication and path are derived from the
  decoded group;
- `group.actor-scoped-visibility` `assign` for a prior ordinary group.

[`PRIMITIVES.md`](./PRIMITIVES.md) fixes the exact low-level signatures and identity returns.
`group.create` is the sole ordinary atomic authoring boundary. Visibility assignment authors a
separate sole-operation control group; no public `undo`, `redo`, `transact`, `commit`, or `abort`
exists.

There is no special "page", "block", "database", "outline", or editor operation in the kernel.
Those products compose the primitives. A binding may provide materialized views and position
capture, while an application may keep a device-local history stack, but neither may create
alternate causal semantics.

## Why tree is a primitive

A tree is not just convenient JSON nesting. Stable node identity plus replicated placement gives an
application deterministic concurrent reparenting, ordering within a parent, recursive application
traversal through bounded direct-child pages, and retraction behavior without rewriting every
descendant. It is the topology needed by block editors,
outlines, file explorers, threaded discussion, scene graphs, and nested task systems.

A generic map of `node -> parent` is insufficient by itself. Concurrent moves can form cycles;
sibling order needs stable positions; retracting a parent races with moving a descendant; losing moves
must remain addressable by later operations. The v1 tree law therefore rejects causally known cycles
at authoring and deterministically suppresses edges created only by concurrency. This keeps every
operation and position instead of dropping whichever update happened to arrive last.

## Convex storage shape

The hosted kernel is an isolated packaged Convex component, not a port of the current Loro storage
adapter. Its app-facing wrapper and component have different trust and identity boundaries:

- the application wrapper reads `ctx.auth`, validates the application's `v.id` and field
  authorization, derives `IdentityKeyV1`, and invokes the package-controlled component function;
- the client never supplies an identity key, component id, actor binding, owner, context root, or
  normalized state;
- application document ids cross into component tables only as validated strings paired with their
  table and field; every `_id` produced by the component remains component-internal; and
- package-exported component calls are wrapper-facing rather than client-public and are limited to
  bounded selector reads, staged authoring admission/finalization, replication `push`/`pull`/receipt,
  and `crdt` / `rev` maintenance. Merge subjects, pages, nodes, hashes, capsules, and physical
  checkpoint installation remain private functions. The component does not depend on inherited
  `ctx.auth`.

Ordinary edits must not patch one shared field head. The selected v1 physical model is an immutable
terminal-group feed with one mutable accumulator per local replica:

1. `crdtFields` stores only field address, immutable lineage and kind, active epoch, detach/removal
   lifecycle, and restore state. Ordinary group admission reads but does not patch it; restore does
   patch it and therefore intentionally conflicts with concurrent old-epoch edits.
2. A successful outer bundle appends at most one `crdtFeedEntries` row per touched field. That row
   holds its terminal members in handler/member order, a bounded normalized capsule, and
   `committedAt: ctx.db.vars.commitTs`. The `(lineage, epoch, committedAt)` index is the feed order;
   members of one entry cannot be split or reordered. `_creationTime` and an opaque pagination
   cursor are not durable feed positions. No field cursor or notification-head row is incremented.
   The commit timestamp is an unresolved placeholder inside that mutation, so the row stores no
   `EntryDigest` or prefix digest: both are derived after commit from the resolved stored value.
   Code in the writing transaction must not compare, serialize, hash, return, or use the
   placeholder as an index bound. The private handler overlay preserves official staged order
   without pretending to have a feed position.
3. `crdtGroups` stores the immutable terminal identity, fingerprint, outer owner, disposition,
   actor/counter/height, and author-context root. Feed rows carry semantic group ids; no reverse
   physical feed id is stored. There is no hosted
   `crdtGroupBodies` table. Admission decodes the request bytes once and atomically publishes the
   compact settlement plus normalized capsule; exact retries compare the ratified length-plus-hash
   fingerprint before any semantic re-execution. The local outbox retains authored bytes until its
   terminal receipt transition, so eliminating the hosted duplicate cannot lose retryable work.
4. `crdtActorBindings` owns `(lineageKey, actor) -> IdentityKeyV1`; `crdtActorClocks` is the mutable
   `(lineageKey, epoch, actor)` causal-scope admission guard. Unrelated actors and epochs never patch
   one another's row. Immutable clock `NodeRefV1` values remain scope-free and reusable. Each immutable context
   publication resolves one recognized causal-context root only to its actor-clock `NodeRefV1` and
   derived maximum height. The context digest alone is not a physical node locator, and a context
   publication is not a historical merge-state pin. Operation references are checked from retained
   group settlements against that clock; admission applies the group to the current working
   state/page/order roots and publishes the newly derived roots. A pull
   receipt may publish a joined pair only by folding the exact hosted feed range itself; no client
   digest is trusted. Sparse clock/state nodes are immutable. Equal canonical hashes may have distinct physical node
   ids so hash deduplication never creates a unique-index write hotspot.
5. `crdtReplicaFields` separately stores one replica's confirmed `FeedPrefixV1` certificate and
   its possibly-ahead working context/state/page/order roots plus physical-page references.
   `crdtReplicaAhead` records groups authored by that replica
   which the working roots have already folded before the corresponding feed entry arrives. A receipt
   folds a bounded feed page into only that replica row; crossing an ahead group is an idempotent
   no-op and removes its ahead record. Same-replica writes serialize intentionally, while different
   replicas do not share a mutable accumulator.
6. A replica may publish an immutable `crdtCheckpoints` manifest only when it has no ahead groups,
   so the manifest represents one exact feed prefix. It stores `throughCommitTs`, entry count,
   prefix digest, complete context/state roots, bounded page and order directories, settlement root, full
   checkpoint semantic root, epoch, and `baseKind = genesis | confirmed | restored`. Its
   `throughCommitTs` is optional: restored/genesis count-zero bases use null and remain discoverable
   by `(lineageKey, epoch, throughCommitTs)`. Fresh replicas start from the greatest proven prefix and
   fold the remaining feed. Concurrent equivalent
   checkpoints may coexist; selecting one never requires patching a field head.
7. `crdtRootPins` records the exact owner union `revision(ownerId:string)` or
   `activeOrigin(ownerId:id(crdtFields))`. Every pin carries the immutable node's `ownerEpoch` and
   exact source `throughCommitTs`, indexed through both
   `(lineageKey, ownerEpoch, owner.kind, owner.ownerId)` and
   `(lineageKey, ownerEpoch, throughCommitTs)`. `revisionFields` pins the exact source epoch,
   checkpoint prefix, and context/state/page/order/settlement roots needed by restore. Restore creates a new
   epoch plus active-origin pins for its reusable clock/state/page-directory/order-directory and
   source-settlement
   `NodeRefV1` values rather than rebasing old identities; those pins remain after source revision
   removal. Retention and semantic roots remain raw 32-byte digests and are never synthetic node
   references.
8. `crdtFields.lineagePreimage` and `crdtLineageAliases.preimage` retain the exact structured final
   or provisional `FieldLineageKeyV1` preimage for collision verification; aliases also keep retired
   tombstones. Full outer settlements
   and acknowledgement deletion remain in the replay tables; they are not reconstructed from
   persistent group rows.

The codec-one schema and its required leading index keys are:

| Table                     | Durable role                                                                                   | Required leading index key                                                     |
| ------------------------- | ---------------------------------------------------------------------------------------------- | ------------------------------------------------------------------------------ |
| `crdtFields`              | address, exact typed lineage preimage/key, kind, active epoch, detach/remove/restore lifecycle | `(table, rowId, field)` and `lineage`                                          |
| `crdtLineageAliases`      | exact typed provisional preimage plus immutable mapping or retired tombstone                   | `alias`                                                                        |
| `crdtActorBindings`       | immutable actor principal                                                                      | `(lineage, actor)`                                                             |
| `crdtActorClocks`         | causal-scope actor admission counter, height, and context publication                          | `(lineageKey, epoch, actor)`                                                   |
| `crdtGroups`              | immutable terminal group identity and disposition                                              | `(lineage, groupId)`                                                           |
| `crdtFeedEntries`         | one bounded ordered terminal capsule per field/bundle                                          | `(lineage, epoch, committedAt)`                                                |
| `crdtContextPublications` | context root resolved only to immutable clock root and maximum height                          | `(lineage, epoch, rootHash)`                                                   |
| `crdtNodes`               | lineage-owned physical logical-node versions for registered `NodeRefV1` bytes                  | complete ref and logical-key version index                                     |
| `crdtReplicaFields`       | replica-local confirmed prefix plus possibly-ahead working roots                               | `(replicaId, lineage, epoch)` and `(lineage, epoch, confirmedThroughCommitTs)` |
| `crdtReplicaAhead`        | accumulator-folded group awaiting its feed position                                            | `(replicaFieldId, groupId)`                                                    |
| `crdtCheckpoints`         | immutable genesis/confirmed/restored exact-prefix base                                         | `(lineageKey, epoch, throughCommitTs)`                                         |
| `crdtRootPins`            | revision/active-origin retention at an exact source epoch and commit cut                       | owner and retention-cut indexes                                                |
| `revisionFields`          | revision field epoch, prefix, roots, and pins                                                  | `(revId, field)`                                                               |

The semantic validator notation in this table is stricter than Convex storage validators. The
storage projection maps refined strings, fixed hex, and `u64Hex16` to `v.string()`; bounded integer
domains to `v.int64()`; bounded arrays to `v.array(itemValidator)`; and uses `v.optional`, `v.id`,
`v.commitTs`, `v.bytes`, `v.number`, and `v.union` directly. Package admission separately checks
canonical spelling, length, range, and cardinality before storage. The reference schema commits one
hash to the projected storage shape and another to storage plus those admission refinements, and
kills a subject that mistakes `v.string()` for sufficient protocol validation.
Both field and alias rows retain the exact `FieldLineageKeyV1` preimage—structured final
`{ table, hostedRowId, field }` or provisional raw `pf1` digest—and recompute kind, body length,
and digest on admission. A digest-only row cannot verify the registered collision assumption, and
a human lineage label or delimiter-parsed string is never a substitute preimage.
`canonicalGroupLength` illustrates the split: its structural `u32` domain stores losslessly through
`v.int64()`, while package admission caps a newly durable group at 262,144 bytes and classifies an
oversized context-free request before publishing group identity.

The unified node table stores a physical logical-node version and the exact payload needed to
verify a complete reference:

```ts
crdtNodes: defineTable({
  lineageKey: fieldLineageKeyV1,
  ownerEpoch: u64Hex16,
  logicalNodeKey: hex64,
  fromCommitTs: v.commitTs(),
  throughCommitTs: v.optional(v.commitTs()),
  presence: v.union(
    v.object({
      kind: v.literal("present"),
      family: v.int64(),
      codec: v.int64(),
      canonicalLength: v.int64(),
      rootHash: v.string(),
      bytes: v.bytes(),
    }),
    v.object({ kind: v.literal("tombstone") }),
  ),
})
  .index("by_ref", [
    "lineageKey",
    "presence.kind",
    "presence.family",
    "presence.codec",
    "presence.canonicalLength",
    "presence.rootHash",
  ])
  .index("by_logical_version", ["lineageKey", "ownerEpoch", "logicalNodeKey", "fromCommitTs"]);
```

One outer transaction emits one coalesced field-feed row and publishes only the final state after
all of its official members have folded in memory. No intermediate member state is a durable
consumer or retention owner, so physical lifetime uses only the commit timestamp and stores no
member ordinal.

`family`, `codec`, and `canonicalLength` are safe exact int64 values because their canonical
domains are `u8`, `u16`, and `u32`; full-domain `u64` values use the separately specified fixed-hex
index spelling. `fromCommitTs` is inclusive and `throughCommitTs` exclusive; `throughCommitTs` is
absent only on the current version. `logicalNodeKey` names one stable
lineage-local tree/page slot and is excluded from canonical bytes. The row carries no mutable
reference count, physical-id edge, or semantic-winner field.

The exact slot grammar is `LogicalNodeKeyV1`. Roots hash
`Droot || scopeKind:u8 || scope || rootRole:u8`, where
`Droot = UTF8("convex-crdt/logical-node-root/v1\0")`; the only valid tuples are causal clock
`(1, CausalScopeV1, 0 clock | 4 settlement)` and state/page/order
`(0, StateScopeV1, 1|2|3)`. Children hash
`Dchild || parentLogicalNodeKey[32] || edgeKind:u8 || selectorLength:u16_be || selector`, where
`Dchild = UTF8("convex-crdt/logical-node-child/v1\0")`. `edgeKind` is closed to: `0 fixedField`
with one-byte field tag; `1 radixChild` with
`prefixBits:u16 || prefixByteLength:u8 || zeroMaskedPrefix || side:u8`; `2 keyedEntry` with
`keyLength:u16 || canonicalKey`; and `3 valueChunk` with
`valueDigest[32] || occurrencePathLength:u16 || occurrencePath || chunkOrdinal:u32`. Directory,
family-page, order, locator, and mark edges use their already-canonical sort key under
`keyedEntry`; multiple child fields of one semantic record append their registered field tag to
that key. A decoder returns each verified child ref paired with this selector. Physical ids,
positions in an array, current rank, labels, and a content ref by itself are forbidden inputs.

`NodeRefV1 { family, codec, canonicalLength, rootHash }` is canonical content identity but not the
Convex document identity. Every semantic root, directory edge, and child-node edge stores that
reference, never a physical component `_id`. A storage record may carry a physical component id as
a non-authoritative lookup hint excluded from canonical bytes and root identity. Readers verify the
hinted row against the complete `NodeRefV1` and fall back to the non-unique complete-`NodeRefV1`
index with `take(1)` when the hint is absent or stale; revisions and root pins remain valid after a
hinted row is removed. Duplicate count therefore cannot make valid state unreadable. A selected row
whose canonical bytes do not reproduce the complete reference is an invariant failure rather than a
reason to scan further.
`by_ref` is lineage-qualified. It may select a byte-verified present copy for a requested
`(lineageKey, NodeRefV1)`, but a row owned by another lineage is never evidence that this lineage
retains a physical version. Interval selection, pin safety, replacement, and removal use only
`by_logical_version(lineageKey, ownerEpoch, logicalNodeKey, fromCommitTs)`; they never use
`by_ref`, even when two lineages or two logical keys contain identical canonical bytes.
The interval query selects the greatest `fromCommitTs <= cut` and verifies the exclusive upper
bound. Multiple retained versions of one hot key remain distinct; releasing one revision never
overwrites or deletes another revision's interval or the current row.
The physical index columns are `family`, `codec`, and `canonicalLength` as exact Convex int64 values
plus `rootHash` as fixed 64-character lowercase hex. This is an index spelling only: canonical
`NodeRefV1` bytes retain their `u8/u16/u32/raw[32]` representation.
Node insertion does not call `.unique()` on a global hash index in the write transaction;
concurrent equivalent physical versions are valid, and a read may choose any present row only after
recomputing its domain-separated hash from canonical bytes. Tables that reference ordinary component records
use real component ids internally; content-addressed node edges are the deliberate exception. Only
the address columns in `crdtFields` contain application row ids, and those remain validated strings
rather than forged component ids.

Every durable revision, checkpoint, and active-origin pin names a complete transaction-boundary
feed prefix. No public revision can retain an intermediate official member state inside one outer
transaction, which is why commit timestamps alone are the exact physical lifetime cuts.

Before replacing one affected logical key, COW range-reads the first checkpoint or root-pin cut at
or after the old version's `fromCommitTs`. All committed cuts are strictly before the writing
transaction's commit timestamp. If none exists, the transaction atomically deletes the old version
and inserts the replacement without comparing or serializing unresolved `db.vars.commitTs`; a
concurrent pin insertion conflicts with the range read. If a cut exists, it closes and retains the
old version. A same-transaction revision captures only the final coalesced post-state. There is no
global closed-version index or sweep cursor: fresh-key churn creates current semantic rows but no
obsolete versions, and affected-key replacement reclaims unpinned predecessors at the same rate it
creates them. A pinned key cannot starve another.

`rev.remove({ numItems }) -> { deleted, isDone }` hides the revision first and preserves a private
removal-owned root/cut/traversal position until bounded retries visit its logical keys and delete
newly unpinned versions after rechecking every remaining cut. Explicit superseded-epoch
`crdt.remove` owns active-origin cleanup analogously. This keeps a long-running active epoch bounded
without a shared reference counter, scheduler, or global mutable head. A crash commits version
replacement, root publication, and eligible deletion together or none; a retry derives the same
rows.

The traversal position is a canonical postorder stack of
`{ logicalNodeKey[32], node:NodeRefV1, nextChild:u16 }`. Each retry reads the exact logical version
covering the retiring cut through `by_logical_version`, decodes the node to exhaustion, re-derives
each child key from its selector, and requires `nextChild <= decodedChildRefCount`. The stack has an
exact 528-frame maximum: 520 family-PageTree routing frames plus eight fixed root/directory/family/
value-occurrence frames. A codec may expose more than 64 child refs but never more than 65,535.
Parents survive until all children are visited; the pin row/cursor survives crashes and is deleted
only when the root is the final postorder item. The executable fixture covers a 128-child node,
actual 528/529 boundary, byte-identical refs under distinct logical keys, and derives the exact
node-version/current-version/pin/cursor document trace rather than equating visits with reads. A
same-key probe range-selects two retained historical intervals plus current state and kills a map
keyed by logical key alone.

Duplicate collapse is opportunistic representation folding, not a second garbage collector. If
required push/checkpoint work has already read or created two rows with the same complete
`NodeRefV1` and byte-identical canonical node bytes, it may retain the existing/older row and delete
at most one other physical copy. It performs no global duplicate scan, never deletes the last copy,
skips when the one-record fold budget was used by a superseded checkpoint, and cannot turn an
otherwise-valid push into a refusal. Exact settled retries write nothing and perform no collapse.
All readers must therefore support verified hint fallback through the complete-reference index;
`crdt.remove` remains the only complete epoch-removal operation.

The custom schema stores no `crdtGroups.feedEntryId`, group/feed `outerSettlementId`, or
`by_feedEntry` index. Feed membership already carries semantic `GroupId` values, groups are
point-readable through `(lineageKey, groupId)`, and outer acknowledgement is keyed by authenticated
owner, replay id, and full fingerprint. The admitting transaction inserts the coalesced feed row and
its immutable group rows atomically, so a permanent physical correlation would add bytes without
authority or a bounded read path. The feed never contains or hashes physical group ids, and abort
exposes neither half.

### Physical family layout

The selected primary relationship is a constrained hybrid. Canonical normalized facts are packed
in immutable family pages. Eligibility winners and exact count summaries are immutable aggregates
in that content-addressed primary graph and are bound to the exact primary state they summarize.
Text/sequence/tree order and visible-length summaries form a separate StateScope-bound immutable
accelerator graph carried by `orderDirectoryRoot`; they are externally paired with, but never hashed
into, the primary state. Neither graph has an independently mutable head. There is no universal
fact-per-row table, no mutable winner or order projection, and no claim
that a Convex index can see the `PriorityKeyV1` records inside a page.

This relationship is selected. Codec one fixes both the semantic page grammar and the partition
sizes: hot fact/projection/aggregate leaves target 16,384 bytes and have a 32,768-byte hard
maximum; directory pages target 4,096 bytes and have an 8,192-byte hard maximum; cold value chunks
target 65,536 bytes and have a 131,072-byte hard maximum. Changing a target changes partition roots
and therefore requires codec two; deployment tuning may reduce receipt/push work bounds but cannot
choose a different page target. A
confirmed replica prefix, checkpoint, or revision pin carries the matching `stateRoot` and
`pageDirectoryRoot`. A causal context publication carries only its clock root and maximum height;
it does not retain a historical materialized pair. `stateRoot` commits to the primary normalized facts;
`pageDirectoryRoot` commits to their exact routing and root-bound aggregate graph. Pairing a new
state root with an aggregate or directory root derived from another cut is an invariant failure.
An aggregate may accelerate a read but never replace the retained losing, hidden, retracted,
owner-inactive, or cycle-suppressed facts from which future state is derived.

The primary fact graph uses deterministic key- and byte-derived radix partitioning. Page membership,
split points, and directory shape depend only on canonical keys and canonical bytes, never arrival
order, physical component ids, current occupancy history, or which replica performed the fold.
Primary leaf keys include enough priority or identity suffix to split a large set sharing one
semantic key. Directory nodes retain bounded routing keys, child `NodeRefV1` values, record/byte
counts, and the aggregates necessary to skip irrelevant subtrees without decoding them. The
production fixture must prove delivery-order root convergence and reject an insertion-history
B-tree whose roots differ for the same normalized facts.

The exact codec-one records are:

```text
SemanticRouteV1 = SHA256(UTF8("convex-crdt/page-route/v1\0") || family:u8 || semanticKey)
PartitionKeyV1 = SemanticRouteV1 ||
                 (pageKind == history ? bitwiseNOT(PriorityKeyV1)[33] : empty)

Fact = SemanticRouteV1[32] || semanticKeyLength:vu32 || semanticKey || PriorityKeyV1[33] ||
       eligibilityFlags:u8 || payloadLength:vu32 || payload
Frame = frameLength:vu32 || Fact

PageScopeV1(family) = family == settlement ? CausalScopeV1 : StateScopeV1

FamilyPage = UTF8("convex-crdt/family-page/v1\0") || PageScopeV1(family) || family:u8 || pageKind:u8 ||
             routingPrefixBits:u16_be || routingPrefix[ceil(bits/8)] ||
             recordCount:vu32 || recordOffsets[recordCount]:u32_be || Frame...

PageTreeNode = UTF8("convex-crdt/page-tree-node/v1\0") || PageScopeV1(family) || family:u8 || pageKind:u8 ||
               nodeKind:u8 || commonPrefixBits:u16_be || commonPrefix[ceil(bits/8)] ||
               recordCount:vu32 || summaryLength:vu32 || summary ||
               (NodeRefV1(FamilyPage) | NodeRefV1(left) || NodeRefV1(right))

StateRoot = UTF8("convex-crdt/state-root/v1\0") || StateScopeV1 || familyCount:vu32 ||
            (family:u8 || NodeRefV1(historyTreeRoot))*

PageDirectory = UTF8("convex-crdt/page-directory/v1\0") || StateScopeV1 ||
                NodeRefV1(StateRoot) || treeCount:vu32 ||
                (family:u8 || pageKind:u8 || NodeRefV1(PageTreeRoot))*
```

`pageKind` is `0 = history`, `1 = eligible projection`, or `3 = aggregate`; tag two is invalid.
`nodeKind` is `0 = leaf` (one family-page ref) or `1 = compressed binary branch` (two nonempty
child refs). Prefixes and child ordering derive uniquely from `PartitionKeyV1`; unary branches are
forbidden. The directory contains one recursive tree root for every reachable history, projection,
and aggregate family. Both roots are therefore O(number of families), while a lookup reads
O(route depth) directory nodes and one selected leaf.
`summary` is `00` for a mixed-key subtree, or `01 || semanticKeyLength:vu32 || semanticKey ||
eligibleCount:vu32 || winnerTag:u8 || PriorityKeyV1?` for a subtree containing exactly one semantic
key. `winnerTag` is zero exactly when `eligibleCount` is zero. Because the summary is inside the
hashed node, a history lookup follows the child with the greatest surviving priority after 4,096
same-key hidden leaders without scanning unrelated leaves.
`PageScopeV1` is derived from the registered family tag, never supplied: settlement history pages
use `CausalScopeV1`; every merge-state history/projection/aggregate family uses
`StateScopeV1`.
Eligibility flags are `bit0 = hidden`, `bit1 = retracted`, and `bit3 = cycle suppressed`; bit two
and bits four through seven are invalid. Owner activity is a container owner-path gate, not a
descendant fact flag. History retains every candidate. An eligible
projection contains only flags-zero records, at most one record per semantic key, chosen by the
greatest complete `PriorityKeyV1`. A selector uses the projection/directory route and must not scan
history to skip a higher-priority ineligible record. Aggregate payloads are family-specific
canonical records but use the same frame, route, partition, and reference rules. Ordered-rank
acceleration is a separate codec and root currency described below; it is never a `PageDirectory`
entry and never an input to `StateRoot`.

Settlement is the same immutable radix family, with `family = settlement`, history page kind,
`semanticKey = groupId[24]`, a zero priority key, zero flags, and the complete
packed settlement payload as described in `CHECKPOINT.md`. Its top-level canonical bytes are
`UTF8("convex-crdt/settlement-root/v1\0") || CausalScopeV1 || factCount:u64_be ||
NodeRefV1(settlementTreeRoot)`. The resulting complete reference also uses family `settlement`. The root is
therefore sensitive to every terminal current-scope fact while retaining the same bounded 16/32
KiB page rules as the other hot families.

Records sort by `(SemanticRouteV1, semanticKey, PriorityKeyV1 descending)` as raw unsigned bytes.
Duplicate `(semanticKey, PriorityKeyV1)` records are invalid. Starting at prefix length zero,
encode the complete candidate leaf. If it is at or below the selected hot target, emit it. Otherwise
split on the next `PartitionKeyV1` bit and recurse, omitting empty children. History has 520
partition bits; all other page kinds have 256. Complemented history priority keeps one semantic
key's candidates contiguous while making ascending partition bytes agree with descending priority.
A single record, or a set sharing its complete partition key,
may exceed the target but must not exceed the 32 KiB hard maximum; values large enough to violate
that rule are `value` nodes referenced by the fact payload. Unused low bits of a routing prefix are
zero. The fixed 520-bit history and 256-bit projection/aggregate radix rules make membership and
roots independent of delivery and insertion history and bound one changed fact to its leaf plus at
most 520 routing ancestors. Directory nodes
use the same radix rule recursively when their canonical bytes exceed the selected directory target.

Every decoder checks minimal `vu32`, count and length bounds before allocation, exact prefix bits,
strict record order, `SemanticRouteV1` recomputation, exact frame exhaustion, eligibility constraints, the
complete child `NodeRefV1`, and outer exhaustion. `PageDirectory` embeds the complete paired
`StateRoot` reference; using a directory from another state cut fails before selector output. The
manifested native vector contains a hidden highest-priority register candidate, retains it in the
history leaf, emits only the lower eligible candidate in projection, and answers the point selector
after decoding one projection record. Its mutants cover first-priority false winners, whole-history
decode, stale state/directory pairing, and insertion-order partitioning.

The codec-one page sizes distinguish hot copied state from cold immutable values:

- hot fact and aggregate leaves target 16 KiB with a 32 KiB hard maximum;
- directory nodes target 4 KiB with an 8 KiB hard maximum; and
- cold hash-addressed value chunks target 64 KiB with a 128 KiB hard maximum because a fact update
  does not copy them.

Those are codec constants. The executable measurement matrix still runs 16, 32, 64, and 128 KiB
hot alternatives to demonstrate why codec one selects 16 KiB and to calibrate transaction work
bounds; it cannot silently choose another root shape. Convex 1.45
allows values smaller than 1 MiB, but a transaction is limited to 16 MiB read, 16 MiB written,
32,000 documents scanned, 16,000 documents written, 4,096 index ranges, and one second of user
query/mutation code. `getDocumentSize` is the exact document-byte oracle and
`ctx.meta.getTransactionMetrics()` is the transaction meter. At the codec-one node shape,
256 copied leaves consume about 4.05 MiB at 16 KiB, 8.05 MiB at 32 KiB, 16.05 MiB at 64 KiB, and
32.05 MiB at 128 KiB before directory, group, capsule, feed, and settlement writes. Thus the old
rough 128 KiB target is not evidence for a hot universal page size.

Cold canonical values are scoped to `StateScopeV1` and use these exact bytes:

```text
ValueDigestV1 = SHA256(DvalueDigest || StateScopeV1 || totalLength:u64_be || CrdtValueBytes)
ValueSlotV1 = DvalueSlot || StateScopeV1 ||
  (00 || inlineLength:u32_be || ValueDigestV1 || CrdtValueBytes |
   01 || totalLength:u64_be || ValueDigestV1 || NodeRefV1(ValueManifestV1))
ValueManifestV1 = DvalueManifest || StateScopeV1 || totalLength:u64_be || ValueDigestV1 ||
  chunkTarget:u32_be || chunkCount:vu32 || (chunkLength:u32_be || NodeRefV1(ValueChunkV1))*
ValueChunkV1 = DvalueChunk || StateScopeV1 || ValueDigestV1 || ordinal:u32_be ||
  chunkCount:u32_be || chunkLength:u32_be || chunkBytes
```

Inline length is at most 1,024 bytes. Larger values split into nonempty 65,536-byte chunks in byte
order, with at most three chunks and 196,608 total encoded bytes. The source is an already validated
production `CrdtValue`; source group bytes are never a value node. Full installation verifies the
whole digest and every complete `NodeRefV1`; later lazy reads touch only intersecting chunks.

Frozen coverage slots and text runs prevent a single legal operation from exceeding the hot-page
maximum. Coverage packs up to 4,096 sorted 25- or 27-byte stable ids inline or into deterministic
16-KiB `coverage-chunk/v1` nodes that repeat state scope, family, identity width, retractor id,
ordinal, start, and count. A text insertion retains one operation/scalar range but splits UTF-8 at
scalar boundaries into deterministic 16-KiB `text-run-fragment/v1` nodes; 32,768 four-byte scalars
therefore remain legal. Owning fact payloads commit the complete fragment references, and root
publication recursively verifies that every cold reference is present and no cold node is orphaned.

Family aggregates remain low-level and exact:

- register, map, and text-mark candidate subtrees carry the highest eligible `PriorityKeyV1`
  result while retaining every candidate;
- count subtrees carry the exact sum of permanent bases and still-reversible contributor deltas;
- set/map subtrees retain frozen coverage edges and summarize visible membership or winner state;
- sequence subtrees retain every placement and fallback while summarizing current placement and
  visible element counts;
- text stores UTF-8 insertion runs with scalar-offset topology, interval/bitmap retractions, and
  interval-packed marks while directory counts support bounded scalar and UTF-8 viewports; and
- tree indexes retain every placement fallback while summarizing current parent and visible
  direct-child counts for one parent-scoped index without discarding cycle-suppressed candidates.
  They carry no global visible-subtree count that would require ancestor-wide rewrites.

Text marks use one exact lineage-scoped index, not per-scalar facts:

```text
TextMarkIndexRootV1 =
  DmarkRoot || StateScopeV1 || textContainerOperationId[25] ||
  NodeRefV1(orderIndexRoot) || NodeRefV1(anchorLocatorRoot) ||
  NodeRefV1(historyTreeRoot) || NodeRefV1(projectionTreeRoot) ||
  NodeRefV1(expandingBoundaryTreeRoot)
```

The history, projection, and expanding-boundary trees use immutable `TextMarkPageV1` leaves and
recursive `TextMarkTreeV1` routing nodes keyed by domain-separated hashes. A leaf binds
`StateScopeV1`, container, family kind, and canonical route prefix; its sorted route/offset table
precedes framed payloads so a point lookup verifies one path and decodes only matching records.
Mark leaves target 16 KiB and have a 32 KiB maximum; record/page, coverage/group,
expanding-candidate/gap, viewport scalar/run/byte, and pages-per-push caps are hard admission limits.

History payloads retain candidate identity, assign/retract kind, priority, key/value distinction,
stable start/end scalar-gap anchors, independent start/end affinity bits, source-stable scalar
intervals, and explicit author-context membership. Projection payloads are disjoint winning
intervals per text-insert operation and key; a winning retract emits absence. Boundary payloads
index only expanding edges. Later or concurrent insertion into an interval interior is included;
each boundary follows its own affinity, and an admitted expanding-boundary insertion extends
transitively. Scalar rank, numeric index, and per-scalar rows are never authoritative.

An incremental mark, visibility, or text-insertion fold reads the old root plus affected paths and
leaves, then writes only changed immutable leaves, ancestors, and root. All work meters derive from
instrumented reads/writes; a whole-index rebuild receives no credit. Source-free reopen uses only
the root, canonical node bytes, and scalar identities delivered by the order index. A mid-document
viewport walks the order/anchor locators and intersecting projection routes. Since every mark node
consumes `StateScopeV1`, restore reuses the exact mark root and pages with zero mark writes. Dynamic
owner activity is checked once through its bounded owner path before projection: an inactive owner
returns an empty result without reading or rewriting mark descendants, and leaves the mark root
unchanged.

Point `text.mark.get/list` does not stab those interval pages. The paired
`orderDirectoryRoot` references `TextMarkAcceleratorV1`, a lineage-scoped lazy overlay
aligned to the counted text rope. `MarkKeyV1 = keyLength:vu32 || UTF8(key)` sorts by
the raw UTF-8 bytes and is its pagination currency. A stable scalar resolves through
`anchorLocatorRoot`; the query follows the scalar's canonical dyadic cover path and
k-way merges referenced immutable mark-map pages. The accelerator domain is
`convex-crdt/text-mark-accelerator/v1\0` and binds StateScope, container, independent
text `OrderIndexRootV1`, locator root, overlay root, visibility root, and boundary
root; it never binds its parent `orderDirectoryRoot`. Candidate
visibility lives in COW bit pages outside the shared range covers. Thus hide/reveal
of a million-scalar mark derived from a legal 4,096-scalar seed and 31 later insertion
runs rewrites three documents in the codec-one vector. An adversarial unaligned range
uses 30 cover nodes under the 40-node worst-case bound, while an
interior insertion rewrites one 21-node counted-rope path plus two roots. Restore
reuses the accelerator bytes and performs one owner-pin write but no mark-node read
or write.

A visibility capsule identifies the bounded facts contributed by its target group, and a set/map
retraction carries its exact frozen coverage, so an update walks only those affected primary and
aggregate paths. Hiding a dynamic container gates its subtree and does not rewrite every descendant.
The order-topology fixture executes bounded winner-parent/cycle suppression, exact 4,096/4,097
cycle-walk outcomes, fallback selection, and a whole-tree-rebuild mutant. Each tree order index is
scoped to one parent, so a single move updates the affected direct-child paths rather than every
ancestor or descendant.

Each order-page measure component (`historicalAnchors`, `visibleItems`, `unicodeScalars`,
`utf8Bytes`, and `utf16Units`) is encoded as unsigned big-endian `u64`. Leaf and branch aggregation
uses checked exact addition. Overflow settles the complete group as `limitExceeded` before any
order page, page version, locator, parent, or directory write; TypeScript must not inherit
`DataView.setBigUint64` wrapping and Rust must not depend on debug-overflow behavior. The native
fixture executes zero, `u64::MAX`, and max-plus-one with zero partial writes.

### Feed cuts and completeness

Convex 1.45 assigns `_creationTime` from function start, not commit, so a late commit may become
visible behind an `_creationTime` boundary already consumed. An explicit `(_creationTime, _id)`
resume key cannot repair that ordering. Convex's `db.vars.commitTs` is assigned at commit and is
documented as strictly increasing for exactly the queue/iteration case in the official
[commit-timestamp contract](https://docs.convex.dev/database/advanced/commit-timestamp).
`law:convex-commit-ts-total-order-v1` scopes the dependency precisely: within one Convex
deployment/database, every successful write transaction receives one resolved signed-int64 commit
timestamp; all placeholders in that transaction resolve identically; and distinct successful write
transactions are strictly ordered by those values in commit order. Values may have gaps. The design
assumes no cross-deployment ordering and no fresh timestamp for a mutation invocation with no
database writes, which Convex treats as read-only. This platform assumption remains pending until
the real-deployment baton witness in [`IMPLEMENTATION-GATE.md`](./IMPLEMENTATION-GATE.md) passes;
neither the readable subject nor a local mock proves it.

Each feed row therefore stores `committedAt: v.commitTs()` and the component indexes
`(lineage, epoch, committedAt)`. The platform guarantee supplies uniqueness across distinct write
transactions. Because every entry written by one outer transaction shares its timestamp, the
one-entry-per-field-per-outer-bundle rule coalesces that transaction to at most one position in each
field feed even when it writes several fields. No unresolved placeholder is inspected in the
authoring transaction.

`FeedPrefixV1` is the server-derived delivery certificate. `throughCommitTs` is a nonnegative
resolved Convex `CommitTs` encoded as an `i64` decimal string at the JSON/test boundary and an
eight-byte signed big-endian integer in canonical bytes; it is `null` only at genesis. `entryCount`
is a `u64` encoded as a canonical decimal string at the JSON/test boundary. Physical component rows
spell every full-domain unsigned `u64` scalar (`epoch`, actor counter, causal height, and entry
count) as fixed 16-character lowercase big-endian hex so Convex indexes preserve unsigned order;
resolved `CommitTs` alone stays native signed int64 under `v.commitTs()`. `contextRoot` is the complete `CausalContextRootV1`; `stateRoot` and
`pageDirectoryRoot` are complete `NodeRefV1` values. `NodeRefV1` encodes `family:u8`
(`clock = 0`, `state = 1`, `directory = 2`, `settlement = 3`, `visibility = 4`, `capsule = 5`,
`container = 6`, `register = 7`, `count = 8`, `set = 9`, `map = 10`, `sequence = 11`,
`text = 12`, `tree = 13`, `value = 14`), `codec:u16_be`, `canonicalLength:u32_be`, and `rootHash[32]`.
For canonical node bytes `B`, the hash is exactly
`SHA256(UTF8("convex-crdt/node-content/v1\0") || family:u8 || codec:u16_be ||
canonicalLength:u32_be || B)`; the complete reference bytes do not include `B`.

```text
FinalBody = tableLength:u32_be || UTF8(table) || hostedRowIdLength:u32_be ||
            UTF8(hostedRowId) || fieldLength:u32_be || UTF8(field)
ProvisionalBody = provisionalFieldLineageDigest[32]
FieldLineageKeyV1 = SHA256(UTF8("convex-crdt/field-lineage-key/v1\0") ||
                            lineageKind:u8 || bodyLength:u32_be || body)
CausalScopeV1 = FieldLineageKeyV1[32] || epoch:u64_be
StateScopeV1 = FieldLineageKeyV1[32]

D0 = SHA256(UTF8("convex-crdt/feed-prefix/genesis/v1\0") || CausalScopeV1)

Entry =
  UTF8("convex-crdt/feed-entry/v1\0") || CausalScopeV1 || committedAt:i64_be ||
  outerOwnerRaw[32] || memberCount:u16_be || for each member in official order:
    groupIdRaw[24] || disposition:u8 || capsuleDigest[32]

EntryDigest = SHA256(Entry)
Dn = SHA256(UTF8("convex-crdt/feed-prefix/step/v1\0") || D(n-1) || EntryDigest)

FeedPrefixV1 {
  lineage, epoch,
  throughCommitTs: null | CommitTs,
  entryCount:u64,
  prefixDigest:Dn,
  contextRoot:CausalContextRootV1,
  stateRoot:NodeRefV1,
  pageDirectoryRoot:NodeRefV1,
  orderDirectoryRoot:NodeRefV1
}
```

These scope currencies are not interchangeable. Groups, capsules, contexts, feed, settlement,
retention, and full-fold wrappers consume `CausalScopeV1`. Immutable normalized facts, family
pages, values, and state/page/order-directory roots consume `StateScopeV1`; an epoch-sensitive fact
must carry its origin explicitly. Clock leaf/branch nodes are scope-free and become epoch-bound only
through the context digest. This split lets restore reuse immutable merge state without weakening
stale-epoch admission.

`stateRoot` is the merge-state root, not the full normalized-checkpoint root. It commits only to
the visibility and container-family facts needed to answer bounded reads and merge future applied
capsules. `pageDirectoryRoot` locates the immutable pages carrying that merge state.
`orderDirectoryRoot` is a source-free physical acceleration commitment paired with this exact feed
prefix, not merge-state authority. Its bytes contain `StateScopeV1` and immutable content references,
but no epoch, receipt cursor, checkpoint cut, or feed-count field; a restored count-zero epoch can
therefore pin the source root byte-for-byte. `TransitionDigestV1 = SHA256(Dtransition ||
GroupFingerprintV1[32])`; all page births caused by one admitted group share that digest and one
group-wide split-ordinal stream. `PageIdV1 = SHA256(DpageId || StateScopeV1 || OrderIndexKeyV1[32] ||
leftPageId[32] || TransitionDigestV1 || splitOrdinal:u16_be)`, with domains
`convex-crdt/order-transition/v1\0` and `convex-crdt/order-page-id/v1\0`. The per-group page-birth
bound rejects before `u16` ordinal exhaustion; restore births no pages.

Each sequence and parent-scoped tree index is an immutable counted B+ rope over stable placement
markers. A placement contributes an open and close marker. Its concurrent children live in an
immutable child index ordered by `(OrderKindV1, AnchorV1, bitwiseNOT(PriorityKeyV1))`; the
priority suffix is already the placement identity and is not repeated. Insertion reads
the adjacent child there and splices its open/close pair before the next sibling's open marker, after
the prior sibling's close marker, or immediately before the anchor's close marker. A visibility,
retraction, winner, or cycle-suppression change changes only the open marker's emission weight and
the root-to-leaf summaries. Losing and inactive markers remain addressable. Tree ropes are scoped to
one parent and answer direct-child reads only, so moving a node updates the old and new parent ropes
without rewriting ancestor subtrees.

Text uses the same child-index rule but does not materialize one marker per scalar. A rope item is a
slice of one immutable UTF-8 insertion fragment. The scalar locator maps `(insertId, scalarOffset)`
to the immutable slice/split index; insertion or retraction at a scalar boundary deterministically
splits the affected slice and splices a child run. Thus the admitted 32,768-scalar run stays packed.
Rope branch summaries are the five checked `u64` measures: historical anchors, visible items,
Unicode scalars, UTF-8 bytes, and UTF-16 code units. Overflow settles `limitExceeded` atomically
before any order node or directory publication.

Locator, parent, version, and child-index metadata are immutable content-addressed keyed B+ maps.
They have no independently mutable head; their complete roots, together with each rope root and its
measure, are entries in the StateScope-bound `OrderDirectoryRootV1`. Rank, stable-anchor capture,
and bounded viewport reads traverse those roots and their summaries. Reopen starts from only the
complete root references and lazily reads the selected paths.

```text
OrderPageV1 =
  UTF8("convex-crdt/order-page/v1\0") || StateScopeV1 || OrderIndexKeyV1[32] ||
  PageIdV1[32] || pageTag:u8 || pageBody

OrderLeafV1 pageBody = itemCount:vu32 || (itemLength:vu32 || OrderItemV1)*
OrderItemV1 =
  0 || PositionIdV1[25] || visible:u8
  1 || PositionIdV1[25]
  2 || ScalarIdV1[27] || scalarCount:u16_be || visible:u8 ||
       utf8Length:u32_be || canonicalUtf8
  3 || OperationIdV1[25]
  4 || PositionIdV1[25] || visible:u8
  5 || PositionIdV1[25]

OrderBranchV1 pageBody = childCount:vu32 ||
  (PageIdV1[32] || NodeRefV1(OrderPageV1) || OrderMeasureV1)*

OrderRootV1 =
  UTF8("convex-crdt/order-root/v1\0") || StateScopeV1 || OrderIndexKeyV1[32] ||
  NodeRefV1(ropeRoot) || NodeRefV1(locatorRoot) || NodeRefV1(parentRoot) ||
  NodeRefV1(versionRoot) || NodeRefV1(childIndexRoot) || OrderMeasureV1

OrderDirectoryRootV1 =
  UTF8("convex-crdt/order-directory-root/v1\0") || StateScopeV1 || indexCount:u64_be ||
  NodeRefV1(OrderDirectoryPageV1)

OrderDirectoryLeafV1 =
  UTF8("convex-crdt/order-directory-page/v1\0") || StateScopeV1 || tag:u8=0 ||
  entryCount:vu32 || (OrderIndexKeyV1[32] || NodeRefV1(OrderRootV1))*

OrderDirectoryBranchV1 =
  UTF8("convex-crdt/order-directory-page/v1\0") || StateScopeV1 || tag:u8=1 ||
  prefixBits:u16_be || prefixByteLength:u8 || maskedPrefix[prefixByteLength] ||
  descendantCount:u64_be || leftCount:u64_be || NodeRefV1(left) ||
  rightCount:u64_be || NodeRefV1(right)

OrderMetadataRootV1 =
  UTF8("convex-crdt/order-metadata-root/v1\0") || StateScopeV1 ||
  OrderIndexKeyV1[32] || mapKind:u8 || entryCount:u64_be || NodeRefV1(rootPage)

OrderMetadataLeafV1 =
  UTF8("convex-crdt/order-metadata-page/v1\0") || StateScopeV1 ||
  OrderIndexKeyV1[32] || mapKind:u8 || 0 || entryCount:vu32 ||
  (keyLength:vu32 || key || valueLength:vu32 || value)*

OrderMetadataBranchV1 =
  UTF8("convex-crdt/order-metadata-page/v1\0") || StateScopeV1 ||
  OrderIndexKeyV1[32] || mapKind:u8 || 1 || childCount:vu32 ||
  subtreeEntryCount:u64_be ||
  (firstKeyLength:vu32 || firstKey || childEntryCount:u64_be || NodeRefV1(child))*

OrderMeasureV1 = historicalAnchors:u64_be || visibleItems:u64_be ||
                 unicodeScalars:u64_be || utf8Bytes:u64_be || utf16Units:u64_be
```

`pageTag` is zero for leaf and one for branch. Tags 0/1 are sequence open/close, 2/3 are
text-slice/text-close, and 4/5 are tree-placement open/close; a page admits only its order kind's
pair. Branches contain 2..64 unique page ids and every embedded reference and measure must equal
the decoded child. Visibility is exactly zero or one. A text slice is a nonempty contiguous range
of one authored operation, has `scalarCount` in 1..32,768, and satisfies
`startOffset + scalarCount <= authoredScalarCount <= 32,768`. Deterministic fragmentation takes the
maximal scalar prefix whose one-record leaf fits the 16 KiB target. All embedded causal identities
have a nonzero actor; widths, UTF-8, tags, counts, hashes, measures, and exhaustion are strict.

Metadata map kinds are locator 0, version 1, parent 2, and child-index 3. Locator keys/values are
`0 || PositionIdV1 || markerTag -> PageIdV1` for sequence,
`1 || OperationIdV1 || fragmentStart:u16_be -> scalarCount:u16_be || PageIdV1` for text slice,
`2 || PositionIdV1 || markerTag -> PageIdV1` for tree placement, and
`3 || OperationIdV1 || 1 -> PageIdV1` for text close. Text predecessor lookup is restricted to the
same OperationId prefix and must contain the requested scalar offset. Version is
`PageIdV1 -> NodeRefV1(OrderPageV1)` with no cut field; parent is
`childPageId -> parentPageId`, with root represented by absence. Child-index is
`OrderKindV1 || AnchorV1 || bitwiseNOT(PriorityKeyV1) -> openPageId || closePageId`, where
`AnchorV1` is `0 root`, `1 PositionIdV1`, or `2 ScalarIdV1`. The priority suffix supplies the
placement identity and must match both located markers. Sequence/tree forbid scalar anchors and
text forbids position anchors.

Metadata leaves contain at most 64 strict-unique raw-byte-sorted rows. Branches contain 2..64
children and repeat each child's canonical first raw key, checked subtree count, and NodeRef. A
65th row splits 32/33; empty is one zero-entry leaf. Point/predecessor reads and insert/replace COW
traverse one verified path, and an identical replace writes nothing. Root counts, first keys,
cross-child ordering, child counts/references, minimal lengths, scope/index/kind/family, checked
sums, and exhaustion are verified. The maximum is 13 B+ pages, or 14 documents including the root
wrapper.

The directory is an immutable binary Patricia tree over raw `OrderIndexKeyV1`. Leaves contain at
most 64 sorted entries; a 65th distinct key splits at the first differing bit, branch fanout is
exactly two, and the maximum path is 256 branches plus one leaf. `maskedPrefix` has exactly
`ceil(prefixBits / 8)` bytes and its unused low bits are zero. Duplicate keys, an overfull leaf,
an invalid prefix, a count disagreement, a missing complete metadata root, and trailing bytes are
invalid. Thus a root-pin removal cursor needs at most 64 child slots for a leaf, two for a branch,
and one for the root; it never inherits an unbounded dynamic-container fanout. None of these bytes contains the feed cut. The externally
paired cut chooses which deterministic transition sequence is folded into these immutable roots.

The hosted feed cut remains the external pairing authority. Folding the same transition-history
base and the same official group sequence must reproduce byte-identical order roots across receipt grouping,
checkpoint cuts, reopen, and language implementation. Local-ahead state uses the durable canonical
outbox order; reconciliation derives from the official feed prefix. Epoch, receipt/checkpoint timing,
physical delivery order of an already commit-ordered prefix, and outer batching are forbidden
inputs. Different valid commit orders may produce different order roots even when primary
`StateRoot` and every materialized observation converge. `StateRoot` never hashes an order root,
and author-context recognition never reads one.

Production starts from the canonical empty order genesis and evolves only by replaying the official
atomic CGRP sequence from the previously published root. A bulk sorted-fact builder is a semantic
or test oracle only: it cannot publish an `OrderRootV1`, replace a root at an equal feed cut, or earn
production byte-equivalence credit.
For every accepted group the fold resolves the retained sparse author-context publication,
recomputes its clock root and maximum height, and derives `causalHeight = maximumHeight + 1` before
forming any `PriorityKeyV1`. A present context leaf has positive counter and height; maximum height
zero is the canonical empty publication. A stale feed member instead embeds its prior epoch and
resolves its prior-scope publication, then records only a terminal refusal at the current processing
cut.

Terminal identity and rejection facts live under a separate `settlementRoot`; the full checkpoint
`semanticRoot` binds the feed cut, context root, merge-state roots, order acceleration, settlement root, and retention
roots. Consequently a rejected entry may advance the delivery cut while leaving `contextRoot`,
`stateRoot`, `pageDirectoryRoot`, and possibly `orderDirectoryRoot` unchanged; an applied semantic no-op advances `contextRoot`
but may leave the merge-state roots unchanged. Both change the settlement root and full checkpoint
root. The v3 logical normalizer's existing
`familyDirectoryRoot` and `semanticRoot` include settlement and cursor data and are canonical
oracles for full-checkpoint equivalence, never aliases for `FeedPrefixV1.stateRoot`.

Durable `disposition` is exactly `0 = applied`, `1 = staleEpoch`, `2 = limitExceeded`,
`3 = dependencyRejected`, `4 = dependencyExcluded`, `5 = invalidGroup`, or
`6 = bundleRejected`. `identityConflict` is an outer pre-admission result and
`dependencyCycle` is unavailable in the production root-only context; neither creates a durable
feed member. A private abort creates no terminal member or feed entry. The
logical `EntryDigest` is the feed-entry identity; physical component `_id`, `_creationTime`, lookup
hints, diagnostic causes, and transport cursors never enter it. `entryCount` counts feed entries,
not applied groups. Every terminal entry advances the delivery cut and prefix digest; rejection may
preserve both causal and merge-state roots, while an applied semantic no-op may preserve only the
merge-state roots.

Genesis has `throughCommitTs = null`, `entryCount = 0`, and `prefixDigest = D0`. Its empty context
is the existing lineage/epoch-bound sparse-context digest over `Empty(0)`. Its empty state and
directory nodes are codec `1` nodes whose canonical bytes are respectively
`UTF8("convex-crdt/normalized-state-empty/v1\0") || StateScopeV1` and
`UTF8("convex-crdt/page-directory-empty/v1\0") || StateScopeV1`; their lengths and registered
node-content hashes form the two `NodeRefV1` values. A hosted read of an empty feed captures
`upperCommitTs = null` and
returns that exact genesis state.

A restore from source epoch `S` to new epoch `N` creates a fresh `CausalScopeV1(N)` feed genesis,
empty settlement root, and active origin owner. It reuses the source actor-clock `NodeRefV1` while
recomputing a distinct context digest under `CausalScopeV1(N)`, and reuses the source
`stateRoot/pageDirectoryRoot/orderDirectoryRoot` references byte-for-byte because their nodes are
lineage-scoped. The origin owner and new epoch publish atomically, so later removal of the revision
owner cannot orphan the active value. The first post-restore edit copy-on-writes only affected state
and order paths. A nested restore selects another captured root set directly; there is no overlay
node, overlay depth, or cumulative rewrite. Current state membership determines which historical
identities may be referenced; the authored epoch still governs group admission and stale retries.

The full-fold vectors certify these roots' exact binary composition, not the cost of installing
them. O(1) restore and bounded first-edit copy-on-write are credited only to the native
instrumented root-pin/store transition; a model that rebuilds from fixture source records and then
reports zero is explicitly insufficient. Real component execution and measurements remain gated.

The conjunction matters. A causal context root proves the applied actor prefix represented by that
root; it does not prove freshness, feed order, rejected entries, or that a replica consumed every
entry through a delivery cut. Conversely, `throughCommitTs` names only the upper delivery boundary. A
confirmed prefix exists only when component code starts at genesis or a stored confirmed prefix and
exhaustively folds the next contiguous commit-timestamp range while recomputing count, digest,
context, and state. `crdtContextPublications` are valid author bases and are never feed-resume bases.
Equal context/state roots may legitimately occur at different feed cuts.

Opaque native pagination cursors are query-bound, non-authoritative continuation tokens valid only
for the same database query. They never enter `crdtReplicaFields`, `crdtCheckpoints`, revisions, or
the wire. Component feed scans use an explicit indexed `gt/lte` range plus bounded `take`, or a
separately reviewed component-compatible helper; built-in `.paginate()` is not used inside the
component. A durable resume uses
`throughCommitTs` and reconstructs the indexed range with `gt(oldThroughCommitTs)` plus a fixed
inclusive upper commit timestamp. A receipt always starts from its component-owned confirmed
prefix; a caller can request less progress but cannot supply a start position or skip the first
unconsumed entry.

The feed is a delivery index, not causal authority. Admission proves a supplied author-context root
against an immutable hosted context/state publication and folds touched normalized state paths. A replica joining
concurrent branches consumes both feed capsules and computes the same complete roots regardless of
receipt page boundaries. Hosted code never reads every actor, mutates a shared Merkle spine, trusts
a client root, scans every candidate row, or rewrites a whole document. Priority candidates are
packed under the 33-byte `PriorityKeyV1` in bounded immutable pages or projections; the production
page codec must prove that hidden, retracted, owner-inactive, and cycle-suppressed candidates cannot
be returned as false winners.

This replaces, rather than renames, the Loro-shaped component roles. Current field-wide opaque
`crdtPayloads` split into terminal identity and normalized feed-capsule roles; requested/ready/failed Wasm
checkpoint jobs become immutable exact-prefix manifests; `clients.peerId/peerIds` become replica
accumulators and actor-local guards; generic CRDT blob chunks are retained only for legacy Loro
migration. Existing revision and file ownership remain, while revision CRDT state becomes explicit
root pins. The durable string token `"loro"` remains readable legacy data and is never
reinterpreted as the native format.

| Current component role                        | Native disposition                                                         |
| --------------------------------------------- | -------------------------------------------------------------------------- |
| `mutations`                                   | full outer settlements plus fingerprint-bound acknowledgement horizon      |
| `replays`                                     | transient transport envelope/lease only; never canonical causal storage    |
| `clients` and peer arrays                     | replica identity/accumulator rows; actors move to actor binding/clock rows |
| `crdtFields` mutable cursor/checkpoint head   | lifecycle/address only; ordinary edits do not patch it                     |
| `crdtPayloads` opaque field effect log        | `crdtGroups` plus bounded normalized feed capsules; no source-body table   |
| `crdtCheckpoints` Wasm request/result job     | immutable, already-normalized exact-prefix manifest                        |
| generic `blobs` / `blobChunks` for CRDT state | legacy Loro read/migration only; native pages use typed bounded records    |
| `revisionCrdt`                                | `revisionFields` plus explicit immutable root pins                         |
| `revisionStaging`                             | unnecessary for native immutable roots; outer transaction owns publication |
| file tables                                   | unchanged; file effects remain members of the same outer settlement        |

### Hosted reads and application projections

Native fields do not pretend to be eagerly materialized columns of the application row. The
environment adapter returns an authorized field whose `get`/`has`/`list` reads are bounded; a native
`ctx.db.get` does not synthesize an unbounded text, sequence, tree, or structural document. The
current Loro eager row overlay remains migration behavior only.

A hosted read captures an immutable cut from three independent bounded index queries in one query
snapshot: the latest feed entry, the greatest `crdtCheckpoints` row, and the greatest
`crdtReplicaFields.confirmedPrefix` for the lineage/epoch. Each query is descending `take(1)` on its
registered index. The greater checkpoint/confirmed `throughCommitTs` is base `B`; genesis is the
base when neither returns a candidate. Equal base timestamps must carry the identical complete
`FeedPrefixV1`, otherwise storage is inconsistent and the read fails rather than choosing one.
`U` is the greater of the latest feed timestamp and `B.throughCommitTs`, and is null only when all
three queries are empty. This remains correct when a retained base exists but packing has removed
all feed entries at or before it; deleting such a prefix without retaining a base is a storage
invariant violation. The only automatic removal that creates that state is the one-record
push-time fold: it may delete one entry at or before a self-contained retained base only when every
base root and separate member settlement resolves. The base publication and deletion are atomic;
a lagging replica installs the greatest complete base before consuming its tail, and a retained
revision restores from its own complete base. Checkpoint deletion, dominated-feed deletion, and
duplicate-node collapse are mutually exclusive choices in one fold. A candidate with another lineage/epoch, an unresolved semantic node reference,
an ahead working root, or a context publication is never a base.

When `U` is nonnull, the read queries the explicit indexed `(B, U]` range with `take(bound + 1)`. The extra
entry proves whether the bounded fold exhausted the captured cut. If it is present, the read returns
the internal catch-up outcome, publishes neither a value nor a derived root, and never labels the
truncated base current. Otherwise it folds only the selected capsules and normalized pages. New feed
entries and better confirmed prefixes invalidate the Convex query through the exact index ranges it
already read; no notification-head row is needed. Selecting a base may not enumerate replicas,
checkpoints, actors, state pages, or pre-base feed history.

A receipt claim is exactly
`{ upperCommitTs, pageEntryCount, entries: [{ entryDigest, capsuleDigests }], result }`, where
`result` carries the claimed `entryCount`, `prefixDigest`, `contextRoot`, `stateRoot`, and
`pageDirectoryRoot`. It carries no start position. The component starts from its stored confirmed
prefix, re-queries `(confirmedThroughCommitTs, upperCommitTs]` with `take(receiptBound + 1)`, and
requires the returned length, order, entry digests, capsule digests, and independently folded result
to equal the claim. A missing, extra, skipped, reordered, changed, or over-bound entry writes
nothing. Appends after the fixed upper bound are outside the read set and result. Receipt, not
ordinary group admission, joins the replica through the current feed; making admission read a moving
tail would recreate same-field OCC without a shared head. Same-transaction write-then-read uses a
private handler overlay: later bounded reads apply earlier staged normalized deltas, and outer
rollback publishes none of them.

The hosted fixture models those operations through a bounded instrumented store rather than public
arrays. Each point lookup records `{ table, key, found, documentsRead, bytesRead }`; each indexed
range records `{ table, index, lowerExclusive, upperInclusive, limit, documentsRead, bytesRead }`;
each semantic-node/page lookup records the complete `NodeRefV1`, hint/fallback path, bytes read,
canonical bytes decoded, records decoded, and logical hashes. Every attempt reports the exact meter
`{ pointLookups, indexedRangeLookups, documentsRead, bytesRead, canonicalBytesDecoded,
recordsDecoded, immutableNodesRead, immutableNodesWritten, hashesComputed, documentsWritten,
documentsDeleted }` plus ordered read ranges and write keys. Values are derived from accesses; no
caller- or fixture-supplied metrics object is accepted. The correct subject has no all-history,
all-replica, all-actor, or all-page enumeration operation.

The fixture's OCC lane starts each modeled transaction from literal per-scope clock leaves and
derives every admission's persistent sparse-clock old/new node diff. Logical conflict-resource keys
are separate from immutable physical clock-node writes. Every physical key is the hash of canonical
node bytes absent from the old transaction store; `129 * applied members` is only a hash-work
ceiling, never an exact `documentsWritten` shortcut. A synthetic-formula mutant is rejected by both
language subjects. This closes the reference write-set arithmetic, not real Convex retry or meter
behavior.

A CRDT-only outer mutation publishes no application document-row after-image. The application row
holds plain authorization, lifecycle, and indexable product metadata; the durable collaborative
value belongs to component state. A mutation changing plain and CRDT state atomically publishes the
ordinary row write and terminal CRDT records in the same outer transaction. Pure CRDT edits may
read the app row for existence/authorization and therefore correctly retry against deletion,
ownership change, detach, or restore, but they do not conflict with one another merely because they
target the same field.

An application may deliberately maintain an indexable preview, timestamp, word count, or other
plain projection. That row is application policy and necessarily serializes every edit that must
update the same exact projection. It should use the narrowest app-owned key or partition rather than
silently patching the parent document. The component cannot create application-table indexes.

A revision is correspondingly two-part: the immutable plain Convex after-image plus one
`revisionFields` entry per native field pinning its epoch, exact feed cut, context root, and state
root. Restore may replace the plain row and patches each field lifecycle/epoch, so its conflict with
concurrent edits is deliberate. It does not serialize a giant materialized JSON field merely to
make that field restorable.

The 1 MiB Convex document limit is a reason to bound every row, not a reason to make one physical row
the universal collaboration abstraction. A Notion-class application should normally keep page
metadata, block topology, and independently edited block content in separately addressable rows or
fields. A tree primitive owns topology; text or other containers own each block's content. Queries
then subscribe to separately addressed rows or fields for the viewport they disclose, and
applications recursively page direct tree children rather than materializing an entire workspace. Smaller
applications may keep several containers together when their bounded working set benefits from one
authored group. The current 64-container group decoder ceiling cannot multiply across 256 groups.
Bundle admission therefore meters the aggregate distinct-container set by decoding every member and
recursively walking every value; a caller-supplied metric is not evidence that the bound holds.

This is the useful part of the existing block-per-row guidance. It is an optimized modeling choice
when blocks need independent application authorization, lifecycle, Convex indexes/subscriptions, or
plain projections. It is not a protocol escape hatch or a requirement that all products mimic
Notion: one native field can scale through typed containers, normalized pages, bounded selector
reads, and bounded field-change after-images. Block rows do not help if every edit still patches
one parent `updatedAt`; an exact global page timestamp necessarily serializes somewhere.

## Undo, revisions, and collection

Undo and revisions solve different problems:

- selective undo policy assigns `group.actor-scoped-visibility` for one prior atomic group; it preserves
  independent foreign work and retains hidden identities for redo;
- a revision is a durable after-image plus causal roots for a whole Convex document;
- restore starts a new field epoch from the revision's matching CRDT state, so stale retries from
  the previous epoch are rejected rather than merged into the restored value.

The core exposes only `group.actor-scoped-visibility` assignment. An application may own and persist
UI history stacks and may clear its redo stack after a new ordinary group; that is application
policy, not another replicated type or public core function. A durable local writer normally
recovers its actor and next counter under an exclusive-writer lock, which keeps same-actor undo
targets usable across reload. Separate concurrent writers use separate actors and cannot hide one
another's groups.

The canonical sparse causal-context root replaces a caller-carried dependency-head list. Reusing one
durable actor across ordinary reloads still reduces state and preserves actor-scoped visibility, but
more than 64 independent writer heads can be represented without actor retirement or destructive
collection. A previously unknown arbitrary join remains inadmissible; the host recognizes only
roots already published or derived left-to-right by the current bounded bundle.

V1 deliberately does not attempt destructive active-epoch causal collection. Visibility facts,
durable position/selection anchors, unresolved local authored envelopes, actor clocks, and enough
settled identity information to classify exact retry remain retained for the lifetime of the
lineage. The hosted design stores no pending group. A shallow snapshot that drops those facts can
make a future concurrent update unmergeable; checkpoint folding changes representation while
retaining the causal meaning.

[`CHECKPOINT.md`](./CHECKPOINT.md) records the accepted internal checkpoint and causal-context design,
including the information that cannot be removed while arbitrary future suffixes, stable tokens,
visibility reassignment, and restore remain valid. Its manifest-listed TypeScript/Rust fixtures are
reference-contract evidence, not a production engine or a collection API.

Two more notes keep production choices separate from the readable semantic codec.
[`IDENTITY.md`](./IDENTITY.md) ratifies fixed-width actor/group/operation identities, versioned retry
and outer-owner fingerprints, and same-mutation provisional field lineage. Its hosted transaction
integration and production codec remain gated. [`READINESS.md`](./READINESS.md) proves why descendant activation must not poison
a valid dependency and archives the rejected hosted-queue direction; it must not progress to
fixtures. [`REPLAY-BUNDLE.md`](./REPLAY-BUNDLE.md) instead fixes causally complete bundle
admission: the local outbox orders unacknowledged causal work, Convex stores only terminal causal
state, and an absent dependency remains a nonterminal private abort rather than hosted pending work
or a persisted group code.
The manifest-listed durability and hosted-transaction fixtures prove that design state machine
through independent TypeScript and Rust subjects. The older `research/replay-bundle.json` model
remains quarantined and is not an alternative source of law. Production adoption still requires the
real local database and Convex transaction/serialization/OCC tests named by the implementation gate.

In that design, `replayWrite` is context-free transport staging. Each official CRDT apply
authorizes and admits only its own next topologically ordered member before installing that member's
speculative delta. Merely reaching an apply for one field cannot authorize sibling members. Final
commit requires complete consumption and rechecks the whole bundle; application refusal rolls every
speculative group/actor/alias write back, while terminal CRDT failure creates rows only for newly
identity-admitted prior members and a newly admitted failing member. Actor/existing-group conflicts
stay outer-only, and existing rows are reproduced rather than rewritten. Pull provenance may carry either a canonical tail group or normalized
facts plus the settlement skeleton needed to reconstruct its authored cut. Restore membership is
the registered sparse-clock-plus-settlement predicate; its real record lookup and implementation of
the final-addressed/retained-alias lineage sum remain production gates. The full
outer settlement is the only whole-mutation idempotency record; acknowledged deletion is an
irreversible horizon after which ordinary-only and mixed replay are new application executions, not
recovery of a removed result.
[`LAW-AMENDMENTS.md`](./LAW-AMENDMENTS.md) explains the repository-law amendments already registered
in `AGENTS.md`; it neither proposes a second contract nor supersedes those laws.

The repository forbids automatic application-data removal and destructive active-epoch causal
collection in v1. The manifest-listed maintenance fixtures are normative reference contracts for
checkpoint, restore, explicit removal, and permanent visibility retention; they do not authorize a
production maintenance policy. A size threshold, timer, or lease expiry must not silently become GC.

## Loro feature disposition

| Loro capability                | Convex-native disposition                                                                      |
| ------------------------------ | ---------------------------------------------------------------------------------------------- |
| Nested containers              | Required, but as single-owner dynamic composition.                                             |
| Movable list/tree              | Required primitive semantics.                                                                  |
| Undo manager                   | Do not embed; retain `group.actor-scoped-visibility` and let the application compose policy.   |
| Awareness/presence             | Outside durable CRDT state; use an ephemeral presence capability.                              |
| Subscriptions/events           | `field.change` emits bounded materialized after-images locally; Convex owns hosted reactivity. |
| JSONPath                       | Exclude. Query application projections or maintain explicit indexes.                           |
| Time-travel UI                 | Exclude; compose UI from `rev.get`, `rev.list`, and `rev.restore`.                             |
| Shallow snapshots              | Exclude as public API; checkpoint/retention machinery remains private.                         |
| Generic arbitrary document API | Exclude; compose the seven registered containers.                                              |

## Cross-library semantic disposition

The custom design is not Loro with names removed. It adopts only low-level behavior that survives
the Convex, boundedness, and data-loss constraints:

| External mechanism                                                                                              | Native decision                                                                                                                                                                                                                               |
| --------------------------------------------------------------------------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| [Yjs relative positions](https://docs.yjs.dev/api/relative-positions)                                           | Adopt explicit left/right association and fixed start/end, but seal scope and the affinity-selected historical anchor in one opaque token.                                                                                                    |
| [Automerge cursors](https://automerge.org/automerge/automerge/struct.Cursor.html)                               | Adopt persistable stable tokens; omit deleted-anchor fallback because hidden, retracted, losing, and cycle-suppressed anchors remain retained and locatable.                                                                                  |
| Yjs transaction origin                                                                                          | Adopt closed `ChangeOrigin` plus the author-result-before-callback ordering; reject arbitrary caller origin metadata.                                                                                                                         |
| [Automerge patch logs](https://automerge.org/automerge/automerge/patches/struct.PatchLog.html) and Loro diffs   | Adopt bounded resumable materialized after-images with reset recovery; do not expose an ephemeral operation-event stream.                                                                                                                     |
| [Automerge per-mark expansion](https://automerge.org/docs/reference/documents/rich-text/) and Loro mark anchors | Adopt per-operation fixed/expanding start/end affinity and interval storage; do not use Loro's document-global key configuration or Y.Text's implicit inherited attributes.                                                                   |
| [Yjs state vectors and binary update diffs](https://docs.yjs.dev/api/document-updates)                          | Keep the equivalent sparse context roots, commit-ordered feed positions, exact feed-prefix certificates, receipts, and normalized capsules internal to the sole Convex replication authority; expose no generic peer-sync bytes.              |
| Automerge change hashes/heads                                                                                   | Keep exact group fingerprints and causal-context roots internal; public authoring returns stable group/operation identity, not arbitrary historical checkout.                                                                                 |
| Automerge block markers                                                                                         | Exclude as a schema choice. Tree topology plus text and owned dynamic containers compose block documents without a special block CRDT.                                                                                                        |
| Automerge conflict inspection                                                                                   | Intentionally exclude. `register` and each map key are deterministic priority-selected registers, not multi-value registers; exposing losing candidates would require a second non-materialized reactive channel and weaken that abstraction. |

The GC tradeoff is also explicit. Yjs can compact update bytes without collecting deleted content;
Loro shallow snapshots choose a cut before which old peers cannot merge; Automerge retains history.
This kernel promises that stable positions and actor-scoped visibility targets remain valid, so
destructive active-epoch GC would violate its own API. Version one therefore has no actor/session
retirement and no destructive causal collapse. It does not store a second hosted copy of canonical
group bodies in the first place: successful admission atomically replaces the request bytes with a
fingerprint, settlement, and normalized capsule, while the local outbox retains the exact bytes
until terminal acknowledgement. Immutable-page packing, redundant physical-node collapse, derived
change-journal retention, and explicit superseded-epoch removal are representation-safe. A future
protocol that wants true active-epoch GC needs a new monotonic minimum accepted context, explicit
retirement, revision and position pins or permanent translations, a closed user-visible refusal for
pre-cut offline work, and crash-complete fixtures. No timer or storage threshold may silently choose
that data-loss tradeoff.

The current server artifacts already remove much of the first-order feature overhead. The vendored
compact source explicitly excludes document handlers, events, subscriptions, undo, awareness, and
JSONPath; linker dead-code elimination also removes unused entry points. The remaining local
artifacts are still large because they carry generic Loro causal/state machinery in three roles:

| Artifact      | Current bytes | Hosted role                                                     |
| ------------- | ------------: | --------------------------------------------------------------- |
| `scalar.wasm` |     1,270,125 | scalar initialization, intent verification, and materialization |
| `loro.wasm`   |     1,115,231 | structural document materialization                             |
| `verify.wasm` |       406,978 | structural update/oplog verification                            |
| **Total**     | **2,792,334** | statically reachable from the component protocol module         |

Replacing those files therefore has a credible cold-start and execution win, but it is not evidence
that merge correctness is easy. The stripped `convex-loro` source alone is about 16,500 Rust lines,
while the new protocol/reference/conformance work already exceeds the size of the eventual happy
path. A prototype merge kernel can be small; a safe replacement also needs canonical codecs,
independent implementations, invalid corpora, bounded whole-bundle admission, migration, revision
roots, fuzzing, and differential performance tests.

## What the current validation does

For each pushed effect, hosted code currently reads the latest ready checkpoint and the applied tail
for exactly that field and generation, bounded by Convex transaction bytes and array counts. It
imports those sources into the selected Wasm verifier, binds the claimed peer to the authenticated
client's registered peers, and asks the verifier whether the candidate bytes are exactly the causal
effect authorized by the application intent. It separately checks effect identity, payload hash,
kind, field address, generation, ordering, and duplicate/conflict settlement. Materialization replays
the same bounded checkpoint and tail; the in-push fold may export a replacement checkpoint.

That process prevents a client from sending arbitrary CRDT bytes under an innocent-looking
application mutation. A pure TypeScript replacement must preserve the property. It may validate the
operation group directly instead of reconstructing a generic Loro document, which is where most of
the expected savings come from.

## Replacement sequence

1. Finish and review the language-neutral semantic, invalid, codec, authoring, and maintenance
   corpora.
2. Keep the slow TypeScript and Rust subjects independent and use them as differential oracles.
3. Implement the production Rust client kernel and pure TypeScript hosted kernel behind new internal
   storage/wire discriminators; do not reinterpret durable `"loro"` history.
4. Benchmark cold load, canonical decode, per-member admission plus final whole-bundle recheck,
   text/tree edits, checkpoint creation, and revision restore against the three existing artifacts.
5. Migrate only new fields first. A later explicit migration can copy a materialized Loro value into
   newly named fields; it must not pretend old Loro causal history is the new format.

The existing Loro path remains the correctness fallback during this sequence, not a public escape
hatch in the new design. [`CURRENT-SYSTEM-AUDIT.md`](./CURRENT-SYSTEM-AUDIT.md) records the concrete
transaction path and current-code mismatches this replacement sequence must address.
