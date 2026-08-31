# Checkpoint and causal-context design

This document is the accepted v1 design contract for the internal `convex-crdt` checkpoint model.
It fixes semantic representation and admission rules, but it is not a public API, production
engine, or authorization to remove active-epoch causal state. The executable reference fixture is
[`maintenance/checkpoint-causal-context.json`](./maintenance/checkpoint-causal-context.json). The
manifested split-root continuation and publication contract is
the `fullFoldBase` section of [`hosted/native-component.json`](./hosted/native-component.json); its TypeScript and Rust subjects are
independent reference implementations, not production hosted engines.

Four mechanisms are deliberately separate:

1. **Full normalization** replaces source group envelopes with future-observable semantic facts.
2. **Canonical causal contexts** replace a caller-authored list of frontier heads with one
   engine-derived context root.
3. **Destructive semantic collection** would make formerly observable facts unreachable. It remains
   prohibited for an active epoch.
4. **Feed-prefix certification** proves contiguous hosted delivery. Causal and merge-state roots
   cannot substitute for that proof: rejection may change neither, while an applied semantic no-op
   may change only the causal root.

A causal-context root may compress dependency fan-in without deleting a single fact. Replica
retirement and destructive garbage collection are therefore not prerequisites for authoring after
more than 64 independent writers.

## Full normalized checkpoint

A checkpoint is immutable and identified by `(field lineage, epoch, throughCursor)`. Its semantic
manifest contains:

```text
NormalizedCheckpointV1 {
  format
  causalScope: CausalScopeV1
  throughCursor
  currentContextRoot
  rootKind:u8
  restoreOrigin? { revId, contextRoot, semanticRoot }
  stateRoot
  pageDirectoryRoot
  orderDirectoryRoot
  settlementRoot
  semanticRoot
}
```

`throughCursor` identifies a storage fold. It is not a causal context or restore-membership proof.
For the Convex-native hosted layout it is the resolved `throughCommitTs`, never `_creationTime` or
an opaque pagination cursor. Other storage bindings may encode their own monotonic cursor under the
same semantic role.
`CausalScopeV1` is the fixed `FieldLineageKeyV1[32] || epoch:u64_be` value defined below;
`StateScopeV1` is the 32-byte `FieldLineageKeyV1` alone. The registry row preserves the structured
lineage preimage. Checkpoint, feed, settlement, capsule, retention, and context domains consume the
causal scope, while immutable merge-state facts/pages, values, and state/page/order-directory roots
consume the state scope. `rootKind` commits the one schema-typed reserved root container. Dynamic
containers remain in the container family. The current context commits to causal membership and
maximum height. `stateRoot` commits to the
merge-state families needed for future applied merges and bounded value reads, while
`pageDirectoryRoot` locates their immutable pages and `orderDirectoryRoot` commits the paired
rank/locator acceleration. `settlementRoot` separately commits to terminal identity and rejection
facts. `semanticRoot` is the full-checkpoint commitment over the feed cut, context root, all four
roots, and retention root. This split is required because a rejected
feed entry may change settlement and checkpoint identity without changing causal or merge state,
while an applied semantic no-op changes causal state without necessarily changing merge state.
For the shared family-page grammar, page scope is derived from its registered family tag:
settlement uses `CausalScopeV1`; every merge-state history/projection/aggregate family uses
`StateScopeV1`. Scope is never caller-selected. Order acceleration has a distinct StateScope-only
codec and root; family `PageDirectory` page-kind tag two is invalid.

The executable v3 logical normalizer predates the physical split: its `familyDirectoryRoot` covers
all logical families, including settlement, and its `semanticRoot` also covers the cursor and
contexts. Those values remain the full-checkpoint oracle. Neither may be copied into
`FeedPrefixV1.stateRoot` or `pageDirectoryRoot`; the physical fixture must derive the split roots
from canonical retained pages and prove that their full composition reproduces the v3 semantics.

| Family     | Canonical facts                                                                                                                                                             |
| ---------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| settlement | Group identity, actor, counter, epoch, outer owner, causal height and context root, canonical length/digest, applied or rejected disposition, and ordinary/visibility kind. |
| visibility | Target ordinary group, control group, visible bit, priority, and author context.                                                                                            |
| capsule    | Every normalized fact contributed by one visibility-addressable ordinary group.                                                                                             |
| container  | Root/dynamic identity, immutable kind, creation provenance, owner operation, and owner link.                                                                                |
| register   | Every candidate that can still surface, with priority, value reference, and provenance.                                                                                     |
| count      | Exact permanent base plus every still-reversible group delta.                                                                                                               |
| set/map    | Contribution tags and exact frozen retraction-to-contribution edges.                                                                                                        |
| sequence   | Element identity, every insert/move position, predecessor, priority, provenance, and retraction.                                                                            |
| text       | UTF-8 runs, scalar identities/boundaries, predecessor topology, retractions, and mark candidates.                                                                           |
| tree       | Node identity, every placement candidate, parent/sibling references, priority, provenance, and retraction.                                                                  |
| value      | Canonical value chunks addressed by content hash.                                                                                                                           |

Families are sorted immutable pages addressed through a directory. The selected physical
relationship is a constrained hybrid: canonical facts are packed in immutable family pages, while
eligible-winner and exact-count aggregates are immutable nodes in the same content-addressed graph
and are bound to the exact fact state they summarize. Sequence/text/tree order and visible-length
acceleration uses a separate immutable `orderDirectoryRoot` paired with the feed cut. There is no
universal fact-per-row primary, no independently mutable winner/order projection, and no shared
projection head. The executable normalizer still uses strict canonical
JSON as its semantic oracle; codec one uses the exact family-page, state-root, and paired-directory
grammar and fixed partition sizes registered in `DESIGN.md`. Real Convex transaction measurements
calibrate bounded work but never change codec-one roots.

The production layout is binary. Each family directory must locate a bounded set of pages for one
point/range lookup, and each variable-length page must carry a bounded-search structure such as a
fixed-width key directory plus record offsets or restart points. Hosted code must be able to compare
keys and decode only selected records from an `ArrayBuffer`; canonical JSON remains an oracle and is
not a production page format. This reduces isolate allocation and decode work, not Convex database
bytes read: the complete selected page still counts against transaction bytes. Page membership,
split points, and directory shape derive only from canonical keys and bytes. An insertion-history-
dependent B-tree, a physical component id, or a replica-local packing decision may not change the
roots. Primary keys include an identity/priority suffix where necessary so a large candidate set
under one semantic key can still split deterministically.

The codec-one hot fact/aggregate leaf target is 16 KiB with a 32 KiB hard maximum; directory nodes
target 4 KiB with an 8 KiB hard maximum. Cold value chunks target 64 KiB with a 128 KiB hard
maximum because a fact update does not copy them. The physical lane still executes 16, 32, 64, and
128 KiB hot-leaf alternatives against real Convex document and transaction meters to calibrate
work bounds and preserve the evidence for the 16 KiB decision; another partition size is codec two.
Convex 1.45's
1 MiB value limit alone is not a sizing argument: one transaction is limited to 16 MiB read,
16 MiB written, 32,000 documents scanned, 16,000 documents written, 4,096 index ranges, and one
second of query/mutation user code. With the codec-one node envelope, copying 256 full leaves costs
about 4.05, 8.05, 16.05, or 32.05 MiB respectively before directory, settlement, capsule, and feed
writes. `getDocumentSize` supplies the document-byte oracle and
`ctx.meta.getTransactionMetrics()` supplies real transaction consumption.

`stateRoot` commits to the canonical primary facts. `pageDirectoryRoot` commits to the exact
routing and aggregate graph and contains only history, projection, and aggregate page kinds.
Every confirmed prefix, checkpoint, and revision pin carries the matching pair; a state root paired
with an aggregate/directory root from another cut is an invariant failure. A context publication
carries only clock root and maximum height and therefore does not pin an obsolete materialized
pair. Aggregates never replace losing, hidden, retracted, owner-inactive, or
cycle-suppressed facts. Register/map/mark subtrees summarize the highest eligible priority; count
subtrees summarize exact sums; set/map subtrees retain frozen coverage and summarize visible
membership/winners. The separate sequence/text/tree order directory summarizes current placement,
order, and visible rank/byte counts while retaining all fallback topology. Text facts pack UTF-8 runs with
scalar-offset topology, interval/bitmap retractions, and interval marks rather than one Convex row
per scalar. Hiding an owner gates its container subtree instead of rewriting every descendant.

The merge-state registry has nine families: visibility, container, register, count, set, map,
sequence, text, and tree. Node-family tag 14 (`value`) is cold content addressed by owning facts;
it is omitted from `StateRootV1` and `PageDirectoryV1`. A checkpoint publisher recursively verifies
every reachable value manifest/chunk, coverage chunk, and text-run fragment before publishing the
paired roots. Missing, reordered, mixed-lineage, wrong-length, wrong-hash, trailing-byte, and orphan
cold nodes are invariant failures.

History partitioning uses `SemanticRouteV1 || bitwiseNOT(PriorityKeyV1)`, so candidates sharing one
semantic key remain contiguous in descending priority. Every PageTree node commits a canonical
single-key or mixed-key summary; the single-key form carries exact eligible count and best complete
priority. The native fixture exercises 4,096 same-key candidates with 4,095 hidden leaders and
selects the surviving winner through bounded tree paths. Page-kind-three retraction aggregates
retain sorted active retractor identities per covered target. Hiding one of two overlapping
retractors keeps the target absent; hiding the second revives it without source bytes or a lifetime
history scan.

`TextMarkIndexRootV1` is a directory `NodeRefV1` over the exact preimage
`DmarkRoot || StateScopeV1 || textContainerOperationId[25] || orderIndexRoot ||
anchorLocatorRoot || historyTreeRoot || projectionTreeRoot || expandingBoundaryTreeRoot`.
History retains assign/retract candidates, priority, key/value distinction, stable scalar-gap
anchors, independent boundary affinity, source-stable intervals, and author-context membership.
Projection contains disjoint winning intervals per insertion operation/key; boundary pages contain
only expanding edges. All three trees use immutable, domain-separated `TextMarkPageV1` leaves and
`TextMarkTreeV1` routing nodes with sorted route/offset tables. No scalar rank, numeric index,
per-scalar row, or whole-page decode is authoritative.

Interior later/concurrent insertion is included. Each boundary expands independently and
transitively according to its affinity. Incremental mark, visibility, and text-insertion folds read
and rewrite only affected tree paths; meters come from the actual node accesses. Viewports use the
order directory and anchor locator before intersecting projection routes. Because all mark nodes
consume `StateScopeV1`, restore reuses the exact mark root/pages without mark writes. Owner
inactivity is checked through the bounded owner path before projection and must not rewrite mark or
scalar descendants.

The source-free point/list accelerator is referenced by the paired
`orderDirectoryRoot`. Its exact top preimage is
`DtextMarkAccelerator || StateScopeV1 || textContainerOperationId[25] ||
orderIndexRoot || anchorLocatorRoot || overlayRoot || visibilityRoot ||
boundaryRoot`; a child never hashes its parent directory. `MarkKeyV1` is minimal
`vu32` UTF-8 length followed by the key bytes;
raw UTF-8 byte order defines pagination. Canonical dyadic cover nodes reference
immutable mark-map pages, while candidate visibility uses separate COW bit pages.
A scalar locator reaches one rope path and merges only maps attached to that path.
The fixture derives its million-scalar range from a legal 4,096-scalar seed plus 31
later insertion runs, has seven cover nodes in that aligned case and 30 for an
unaligned adversarial range under the 40-node bound, reads seven documents for a
64-key page, rewrites no cover node on hide/reveal, and reuses the identical root
after restore. The owner-pin write remains explicit even though mark-node writes are zero.

Visibility capsules and frozen set/map coverage identify the bounded affected paths. The fixture
must measure that write amplification directly and prove that tree cycle-summary updates do not
silently rebuild a whole tree. `PriorityKeyV1` is compared inside canonical bytes; Convex cannot
index records inside a page, so no one-row winner claim receives credit.

### Settlement and normalized-capsule codec

Source-free folding needs two immutable artifacts with different jobs. `crdtGroups` retains the
canonical settlement fact used by exact retry and the settlement/checkpoint roots. A normalized
capsule retains only the merge delta needed to advance the sparse context and merge state. Copying
the complete settlement into every capsule adds bytes without adding authority. The decomposition
and byte grammar are selected and execute in both languages through the manifest-listed
`maintenance/normalized-capsule-v1.json` vectors.

```text
SettlementFactV1 =
  CausalScopeV1 || groupId[24] || outerOwner[32] || causalHeight:u64_be ||
  authorContextRoot[32] || canonicalGroupLength:u32_be || groupFingerprint[32] ||
  disposition:u8 || appliedKind?

SettlementPagePayloadV1 =
  outerOwner[32] || causalHeight:u64_be || authorContextRoot[32] ||
  canonicalGroupLength:u32_be || groupFingerprint[32] || disposition:u8 || appliedKind?

NormalizedCapsuleV1 =
  CausalScopeV1 || groupId[24] || deltaTag:u8 || payload
```

Actor and counter derive from `groupId`. `appliedKind` is present exactly when `disposition` is
`applied` and is `ordinary` or `visibility`; a rejected group may fail before its body kind is
knowable. The settlement fact supplies priority height, author context, exact-retry
length/fingerprint/owner, and the terminal disposition without retaining a hosted source body. A
receipt point-reads it by scoped group identity and fails before writing if any feed, settlement, or
capsule identity disagrees. The context field is the raw digest portion of `CausalContextRootV1` and
must resolve through a retained context publication to the complete clock `NodeRefV1` and maximum
height. Admission proves `causalHeight = authorMaximumHeight + 1` before retaining the fact.

`NormalizedCapsuleV1` is a `NodeRefV1` with `family = capsule` and `codec = 1`; its capsule digest is
therefore exactly the registered node-content `rootHash`. The complete capsule `NodeRefV1`, not
only its digest, is retained on immutable group metadata so lookup can use the nonunique complete-ref
index and verify the selected bytes. Capsule `deltaTag` is `none`, `ordinary`, or `visibility`; it
does not repeat the settlement disposition. `none` has no payload and is the deterministic capsule
for a newly retained rejection. `ordinary` adds `sourceOperationCount:vu32` followed by exactly that
many framed composite delta records in source-ordinal order. Ordinal is the zero-based record index,
so 256 operations use indices `0..255` without spending one ordinal byte per record. A `noEffect`
record preserves an authored operation that has no permanent merge fact. `visibility` adds exactly
`targetGroupId[24] || visible:u8`; its operation ordinal is always zero. Capsule delta tag must agree
with the settlement's rejected/applied kind.

The capsule byte grammar is closed:

```text
Dcap  = UTF8("convex-crdt/normalized-capsule/v1\0")
Dflineage = UTF8("convex-crdt/field-lineage-key/v1\0")
FinalBody = tableLength:u32_be || UTF8(table) || hostedRowIdLength:u32_be ||
            UTF8(hostedRowId) || fieldLength:u32_be || UTF8(field)
ProvisionalBody = provisionalFieldLineageDigest[32]
FieldLineageKeyV1 = SHA256(Dflineage || lineageKind:u8 || bodyLength:u32_be || body)
CausalScopeV1 = FieldLineageKeyV1[32] || epoch:u64_be
StateScopeV1 = FieldLineageKeyV1[32]

NormalizedCapsuleV1 = Dcap || CausalScopeV1 || groupId[24] || delta

delta =
  00                                                        // rejected / none
  01 || sourceOperationCount:vu32 || RecordFrame...         // applied ordinary
  02 || targetGroupId[24] || visible:u8                     // applied visibility

RecordFrame = frameLength:vu32 || recordTag:u8 || payload[frameLength - 1]
```

`frameLength` includes the tag and excludes its own `vu32`; zero is invalid. An ordinary capsule has
exactly `1..256` frames and the frame index is the source ordinal. The count is bounded before any
proportional allocation. Each frame is decoded through a bounded zero-copy subreader and both the
subreader and outer reader must end exactly. Tags `0x00..0x7f` and `0x92..0xff` are invalid under
capsule codec one, so authored operation bytes cannot be mistaken for normalized facts and unknown
tags cannot be skipped as an extension mechanism.

| Tag    | Normalized record    | Canonical payload |
| ------ | -------------------- | ----------------- |
| `0x80` | `noEffect`           | empty             |
| `0x81` | `container`          | `kind:u8          |     | ownerOrdinal:u8    |     | ownerPath`          |
| `0x82` | `registerCandidate`  | `address          |     | value`             |
| `0x83` | `countDelta`         | `address          |     | signedMagnitude`   |
| `0x84` | `setContribution`    | `address          |     | value`             |
| `0x85` | `setRetraction`      | `address          |     | value              |     | operationIdSet`     |
| `0x86` | `mapCandidate`       | `address          |     | stringKey          |     | value`              |
| `0x87` | `mapRetraction`      | `address          |     | stringKey          |     | operationIdSet`     |
| `0x88` | `sequenceInsert`     | `address          |     | nullablePositionId |     | value`              |
| `0x89` | `sequencePlacement`  | `address          |     | elementId[25]      |     | nullablePositionId` |
| `0x8a` | `sequenceRetraction` | `address          |     | elementId[25]`     |
| `0x8b` | `textRun`            | `address          |     | nullableScalarId   |     | nonemptyString`     |
| `0x8c` | `textRetraction`     | `address          |     | scalarIdSet`       |
| `0x8d` | `textMarkAssign`     | `address          |     | affinity           |     | startBoundary       |     | endBoundary         |     | scalarIdSet |     | stringKey  |     | value` |
| `0x8e` | `textMarkRetract`    | `address          |     | affinity           |     | startBoundary       |     | endBoundary         |     | scalarIdSet |     | stringKey` |
| `0x8f` | `treeInsert`         | `address          |     | nullableNodeId     |     | nullablePositionId  |     | value`              |
| `0x90` | `treePlacement`      | `address          |     | nodeId[25]         |     | nullableNodeId      |     | nullablePositionId` |
| `0x91` | `treeRetraction`     | `address          |     | nodeId[25]`        |

Body-codec leaf encodings are reused exactly for addresses, strings, values, signed magnitudes,
nullable fixed identities, kinds, and `vu32`. Capsule values are always inline under codec one;
value-family nodes are a state/page packing concern, never an alternate capsule encoding. Sets are
`vu32 count || fixed-width items`, strictly increasing by raw unsigned bytes and duplicate-free.
Adding or changing a record requires capsule codec two; codec one never accepts optional suffixes.

Owner paths use `segmentCount:vu32`, followed by `0x00 || stringKey` for an object segment or
`0x01 || arrayIndex:vu32` for an array segment. The empty path publishes a reference as the whole
value. The segment count is at most the value nesting limit of 16. `ownerOrdinal` identifies a later
value-bearing record in the same capsule, and the path must land on the creating operation's
reference exactly once. This semantic path limit does not by itself bound encoded repetition across
a whole capsule. The encoder therefore meters the exact owner-path slice from `segmentCount`
through the final segment across every container record and rejects above 65,536 bytes as
`limitExceeded / ownerPathBytesPerGroup` before constructing a durable row.

The complete canonical capsule is limited to 589,824 bytes (576 KiB), checked incrementally by a
bounded encoder as `normalizedCapsuleBytes`. This is not an estimate of Convex serialization. It is
a protocol byte ceiling deliberately below Convex's 1 MiB document limit. The conservative
derivation is 564,909 bytes:

```text
262,144  complete authored group (overcounts every copied source leaf and identity)
221,184  8,192 newly frozen identities at the widest 27-byte identity width
 65,536  aggregate encoded owner paths
 14,336  two 28-byte historical mark boundaries for each of 256 frames
  1,024  three-byte frame length plus one normalized tag for each of 256 frames
    109  maximum domain, fixed 40-byte CausalScopeV1, group, delta, and count header
     64  one derived owner ordinal for each of at most 64 containers
    512  two-byte frozen-set count for each of 256 frames
-------
564,909
```

The 24,915-byte remainder is reserved protocol headroom, not permission for another field. The
fixture constructs 65,536 owner-path bytes from real segments, accepts it, rejects the next byte,
recomputes every capsule `NodeRefV1`, and rejects a capsule one byte over 576 KiB before hashing or
allocation. Hosted admission atomically publishes the fingerprint, settlement, and normalized
capsule; it has no hosted group-body table. The client outbox alone retains authored source bytes
until terminal receipt.

Mark affinity is one byte: bit zero means the end expands, bit one means the start expands, and bits
two through seven must be zero. A boundary is `0x00` absolute start, `0x01` absolute end,
`0x02 || scalarId[27]` immediately after a historical scalar, or `0x03 || scalarId[27]` immediately
before one. The scalar set is the exact frozen initially covered set. It must be nonempty,
duplicate-free, contiguous, in the addressed text container, and visible in the frozen author view.
Fixed start encodes `before(first)`, expanding start encodes `after(predecessor)` or absolute start,
fixed end encodes `after(last)`, and expanding end encodes `before(successor)` or absolute end.
Settlement author context plus earlier frame ordinals supplies the known-at-author-cut distinction.

`noEffect` is emitted only for `countAdd(0)` and set/map retractions whose frozen coverage is empty.
It preserves the source ordinal. Losing candidates, hidden operations, retracted topology, moves,
and zero-net multi-operation groups retain their individual visibility-sensitive facts.

Strict decoding checks the hard capsule length before hashing, verifies the complete capsule
`NodeRefV1`, then domain/scope/group,
delta, bounded frame counts and lengths, leaf values, exact reader exhaustion, cross-record
ownership/kind/causal/frozen-coverage invariants, and finally agreement with the settlement row.
Failure precedence is noncanonical varint, declared limit, truncation, unknown tag or payload,
inner trailing bytes, cross-record semantic mismatch, then outer trailing bytes. Corrupt persisted
capsule bytes are a storage invariant failure, not `invalidGroup`; normalization failure during
admission aborts before settlement or feed publication.

Ordinary records retain normalized facts rather than authored selectors: set/map retractions carry
their frozen covered operation ids; container creation carries the derived unique owner ordinal and
canonical owner value path; text insertion remains one nonempty UTF-8 run; sequence/tree insertions
expand deterministically into their value/node and placement facts. Operation, element, node,
position, scalar, contributor, and `PriorityKeyV1` identities derive from group id, settlement
height, source ordinal, and scalar offset rather than being repeated per record. Canonical values,
addresses, nullable ids, scalar/id lists, signed magnitudes, and `vu32` leaf framing reuse the
production body codec. The owner-path grammar must add a bounded segment list whose segment tag is
object UTF-8 key or array `vu32` index. Text-mark records must retain the paired historical boundary
anchors, independent fixed/expand start and end affinity bits, and initial frozen scalar coverage;
these are not derivable after source removal and must first be added to the authored production
operation codec.

For each official-order feed member, a source-free fold verifies the entry digest, settlement row,
complete capsule reference, capsule bytes and digest, then incorporates the settlement fact. A
rejected member stops there. An applied member advances the actor-clock leaf from the settlement and
applies its ordinary records or one visibility candidate, recomputing only affected immutable
paths. Delivery, causal, merge-state, settlement, and full-checkpoint roots remain separate
accumulators. The durable continuation value is exact:

```text
FullFoldBaseV1 {
  feed: FeedPrefixV1
  clockRoot: NodeRefV1                 // family = clock
  contextMaximumHeight:u64
  settlementRoot: NodeRefV1           // family = settlement
  retention: EpochRetentionV1
  retentionRoot[32]
  semanticRoot[32]
}

EpochRetentionV1 {
  rootKind:u8                                  // the one reserved root container
  restoreOrigin?: RestoreOriginV1
}

RestoreOriginV1 {
  revId
  sourceEpoch:u64
  sourceThroughCommitTs: null | CommitTs
  sourceEntryCount:u64
  sourcePrefixDigest[32]
  sourceContextRoot[32]
  sourceClockRoot: NodeRefV1
  sourceStateRoot: NodeRefV1
  sourcePageDirectoryRoot: NodeRefV1
  sourceOrderDirectoryRoot: NodeRefV1
  sourceSettlementRoot: NodeRefV1
  sourceContextMaximumHeight:u64
  sourceRetentionRoot[32]
  sourceSemanticRoot[32]
}
```

`FeedPrefixV1.orderDirectoryRoot` appears immediately after `pageDirectoryRoot`, and the complete
base carries that same root. It is a source-free physical acceleration commitment externally paired
with one exact hosted feed prefix, not merge-state authority. Its canonical root bytes are
StateScope-only and contain no epoch or feed-cut fields, so a restored count-zero epoch reuses the
source root byte-for-byte. `TransitionDigestV1` is
`SHA256(Dtransition || GroupFingerprintV1[32])`; every page birth caused by one admitted group uses
that digest and one group-wide split-ordinal stream. `PageIdV1` is
`SHA256(DpageId || StateScopeV1 || OrderIndexKeyV1[32] || leftPageId[32] ||
TransitionDigestV1 || splitOrdinal:u16_be)`. The domains are respectively
`convex-crdt/order-transition/v1\0` and `convex-crdt/order-page-id/v1\0`. The per-group page-birth
bound rejects before the ordinal can exceed `u16`; restore births no pages. Epoch, receipt
pagination/timing, checkpoint timing, local delivery order, and outer mutation batching are
forbidden inputs.
Each sequence and parent-scoped tree index is an immutable counted B+ rope of stable placement
open/close markers. An immutable child index orders concurrent children by
`(OrderKindV1, AnchorV1, bitwiseNOT(PriorityKeyV1))`; the priority suffix already supplies the
placement identity. A deep insertion therefore splices beside an adjacent
sibling or the anchor close marker without rewriting ancestor subtrees. Visibility and winning
placement changes rewrite only the open-marker emission weight and its rope path; historical losing,
hidden, retracted, and cycle-suppressed markers remain locatable. Text rope records are slices of an
immutable UTF-8 insertion fragment rather than one record per scalar; the scalar locator maps
`(insertId, offset)` to its slice/split index. Locator, version, parent, and child-index maps are
immutable content-addressed keyed B+ maps whose complete roots are bound by `orderDirectoryRoot`, not
mutable physical rows or heads.

Codec one fixes these byte preimages (the expanded tuple meanings are in `DESIGN.md`):

```text
OrderPageV1 = DorderPage || StateScopeV1 || OrderIndexKeyV1[32] || PageIdV1[32] ||
              pageTag:u8 || pageBody
OrderLeafV1 = itemCount:vu32 || (itemLength:vu32 || OrderItemV1)*
OrderBranchV1 = childCount:vu32 ||
                (PageIdV1[32] || NodeRefV1(OrderPageV1) || OrderMeasureV1)*

OrderMetadataRootV1 = DmetadataRoot || StateScopeV1 || OrderIndexKeyV1[32] ||
                      mapKind:u8 || entryCount:u64_be || NodeRefV1(rootPage)
OrderMetadataLeafV1 = DmetadataPage || StateScopeV1 || OrderIndexKeyV1[32] ||
                      mapKind:u8 || 0 || entryCount:vu32 ||
                      (keyLength:vu32 || key || valueLength:vu32 || value)*
OrderMetadataBranchV1 = DmetadataPage || StateScopeV1 || OrderIndexKeyV1[32] ||
                        mapKind:u8 || 1 || childCount:vu32 || subtreeEntryCount:u64_be ||
                        (firstKeyLength:vu32 || firstKey || childEntryCount:u64_be ||
                         NodeRefV1(child))*
```

The domains are `convex-crdt/order-page/v1\0`, `convex-crdt/order-metadata-root/v1\0`, and
`convex-crdt/order-metadata-page/v1\0`. Leaf item tags are sequence open/close 0/1, text
slice/close 2/3, and tree-placement open/close 4/5. Metadata map kinds are locator/version/parent/
child-index 0/1/2/3. Leaves hold at most 64 rows, branches 2..64 children, and 65 splits 32/33;
empty is one empty leaf. Raw-key order, child first keys/counts/refs, measures, scope/index/kind/
family tags, nonzero embedded actors, minimal lengths, canonical booleans/UTF-8, checked sums, and
exhaustion are strict.

The top-level order directory is itself bounded rather than a flat list of lifetime containers.
Its root bytes are `DorderDirectoryRoot || StateScopeV1 || indexCount:u64_be ||
NodeRefV1(directoryTreeRoot)`. A leaf is `DorderDirectoryPage || StateScopeV1 || 0 ||
entryCount:vu32 || (OrderIndexKeyV1[32] || NodeRefV1(OrderRootV1))*` with at most 64 entries. A
branch is `DorderDirectoryPage || StateScopeV1 || 1 || prefixBits:u16_be ||
prefixByteLength:u8 || maskedPrefix || descendantCount:u64_be || leftCount:u64_be ||
NodeRefV1(left) || rightCount:u64_be || NodeRefV1(right)`. The page and root domains are respectively
`convex-crdt/order-directory-page/v1\0` and `convex-crdt/order-directory-root/v1\0`. Entries sort by
raw index-key bytes; the immutable binary Patricia split uses the first differing bit, has fanout
two, and is at most 256 branches plus one leaf. Unused prefix bits are zero. This makes point lookup,
copy-on-write publication, and postorder root-pin removal bounded even as dynamic containers
accumulate for the lifetime of the lineage; a removal-cursor frame needs at most 64 child slots for
a leaf, two for a branch, and one for the root.

Every fold of the same base and commit-ordered prefix therefore derives the same order root across
receipt grouping, checkpoint cuts, reopen, and implementations. Different valid commit histories
may retain different order roots even when canonical CRDT state and all observations converge;
`stateRoot/pageDirectoryRoot` remain operation-set/schedule-convergent canonical facts and never
hash the order root. Restore pins the source order root with zero order-node writes; its first edit
copy-on-writes only the affected immutable paths.

Production starts from canonical empty order genesis and evolves only by replaying the official
atomic CGRP sequence from the prior published root. A bulk sorted-fact builder remains a semantic
or test oracle only and can neither publish an `OrderRootV1` nor replace an equal-cut root.
Each accepted group's retained sparse author context is recomputed before its priority is formed:
the fold verifies the clock root and maximum height, then derives `causalHeight = maximumHeight +
1`. A maximum of zero uses the canonical empty publication; every present actor leaf has positive
counter and height. A stale member carries its old epoch and old-scope publication and contributes
only the terminal refusal at the current processing cut, never an order transition.

The exact retention and semantic hash compositions are registered by
`law:crdt-full-fold-base`. Codec one commits only the one reserved root's `rootKind:u8`;
dynamic containers remain in the container family rather than duplicating a plural root catalog. Settlement facts
reuse `FamilyPageV1` with family `settlement`, group id as semantic key, zero priority and flags,
and `SettlementPagePayloadV1` as payload; page scope and semantic key restore the omitted logical
fields without repeating them per record. `SettlementRootV1` commits the deterministic recursive
settlement page-tree root and exact `u64` fact count under its registered domain; its 16 KiB target,
32 KiB maximum, and missing/extra/duplicate-fact rejection are the same as other hot history pages.
A confirmed replica newer than every checkpoint stores and pins the
complete base. Equal-cut selection compares the complete structure, not only `FeedPrefixV1`. The
wire receipt result carries the registered count/digest/context/state/page/order fields; settlement, retention, clock
witness, and full-root continuation are independently derived and stored by the host.

Mutable reachability owners are not retention-root inputs. Replica acknowledgements, revision pins,
active-epoch origin pins, and durable anchors may change without a feed entry; including them would
make two valid bases at the same cut disagree. They instead own the immutable graph separately. A
restored epoch atomically creates its own origin owner, so removing the revision owner cannot orphan
the active value. `revisionFields` captures the complete source base. The restored epoch's count-zero
base carries its own genesis prefix digest and an empty new-epoch settlement root. It reuses the
source clock `NodeRefV1` byte-for-byte while recomputing `CausalContextRootV1` under the new
`CausalScopeV1`; source and restored context digests therefore differ even though the clock node is
identical. Because state, page-directory, order, and value nodes consume `StateScopeV1`, restore also
reuses the source `stateRoot`, `pageDirectoryRoot`, and `orderDirectoryRoot` byte-for-byte in O(1)
authority work. The active-origin owner separately pins the source epoch's settlement root under
its causal-scope role; the restored count-zero checkpoint's empty new-epoch settlement root does
not replace or satisfy that source pin. A future applied group copy-on-writes only affected
lineage-scoped paths. Nested
restore selects the captured roots directly and has no overlay chain or overlay-depth field. The
active origin pin is installed atomically with the new epoch before its revision owner can be
removed. Visibility facts stay in the captured merge state and remain retained for the lifetime of
a v1 lineage; epoch retention has no separate horizon input.

The full-fold fixture proves the exact wrapper, context, retention, settlement, and semantic-root
preimages; equality among fixture-supplied source/restored root records is not evidence of O(1)
restore by itself. That evidence belongs to the native instrumented root-pin transition, which
derives an empty restore access/write set, reopens from canonical node bytes, and meters only the
copy-on-write paths of the first post-restore edit. Production remains separately gated.

A base is selectable only after all referenced nodes and hashes verify. Nodes may be prepared first,
but publication of the base owner, replica confirmation, and ahead-record removal is atomic. A crash
before publication leaves the old base authoritative; a lost response after publication reopens at
the new base and an exact receipt retry writes nothing. If transaction limits ever require staged
construction, the candidate manifest is immutable and unselectable until one final compare-and-
publish transaction. Abandoned candidates are unreachable storage, never fallback authority.

The manifest-listed hosted transaction and native-component fixtures close which terminal
dispositions create a new immutable settlement/feed member. The phase matrix is:

- a newly applied group writes one settlement, one capsule, and one feed member;
- a newly identity-admitted deterministic semantic rejection writes one rejected settlement, one
  deterministic no-delta capsule, and one feed member; newly admitted earlier siblings that the
  outer bundle rolls back settle `bundleRejected`, while unreached later members remain outer-only;
- exact existing applied/rejected groups reproduce with no group, capsule, or feed write;
- existing-group fingerprint/owner conflicts, actor-owner conflicts, application refusal,
  handler-result mismatch, provisional mapping failure, missing author context or referenced
  contributor, infrastructure
  failure, OCC exhaustion, and private abort are outer-only or nonterminal and create no group/feed;
- context-free raw/aggregate limit failures are outer-only, while an identity-admitted deterministic
  semantic limit may durably settle `limitExceeded`; an unknown, later, self-derived, or cyclic root
  takes the private missing-context path without establishing group identity; and
- unseen old-epoch work may durably settle `staleEpoch` only after normal active-lineage
  authorization and identity admission; retired-lineage/tombstone rejection stays outer-only.

One field's outer mutation coalesces only those newly durable members into one official-order feed
row. An attempted identity conflict against an already retained group cannot create a second fact
under that identity merely because `identityConflict` is a registered outer result.

The manifest-listed normalized-capsule and native-component fixtures close the settlement page
domains and ordering, retention-root input, full `semanticRoot` composition, capsule byte ceiling
and allocation precedence, complete-`NodeRefV1` use, and old-epoch settlement-root inclusion as v1
design choices. They are not production storage evidence: real Convex row/chunk representation,
transaction metrics, and adapter behavior remain implementation gates.
Page sizes, page keys, mark/text packing, restart points, directory shape, value deduplication,
eligible-winner projections, and exact split-root composition do not enter capsule bytes.

### Source-free equivalence

After normalization, the semantic subject must reopen with no source `Group` envelope or operation
array available. For any legal future suffix, it must match an independent full-source subject for:

- delivery and exact-retry outcomes;
- materialized values and active containers;
- frozen retraction coverage;
- position and scalar resolution;
- restore membership and stale-epoch classification; and
- the next canonical checkpoint.

The same causally closed prefix delivered in every topological order must produce identical
checkpoint bytes. A test that merely renames source groups to `baseGroups`, or falls back to a source
lookup, is not a normalization proof.

Source-free equivalence is the hosted storage contract, not a later deletion opportunity. Authored
request bytes are transient mutation input. The admitting transaction decodes and normalizes them,
then atomically publishes the settlement, verified normalized capsule, immutable nodes, and feed
member; it never inserts a hosted source-envelope or authored-body row. The durable local outbox
keeps the authored bytes until it installs a terminal hosted receipt, which is the crash boundary
that makes an ambiguous request safe to re-offer under its original identity.

## Canonical sparse causal context

One group commits to exactly one `CausalContextRootV1`; it does not carry caller-selected direct
dependencies or residual heads. The context is a persistent sparse binary Merkle trie keyed by the
128-bit actor id. An actor leaf contains:

```text
ActorClockLeafV1 { actor[16], throughCounter:u64, terminalHeight:u64 }
```

Actor paths consume the actor bits most-significant first. All integers below are unsigned
big-endian. Let `H` be SHA-256 and `depth` range from `0` at the root through `128` at a leaf:

```text
Leaf(actor, counter, height) = H(0x00 || actor || counter:u64 || height:u64)
Empty(depth)                 = H(0x02 || depth:u8)
Branch(depth, left, right)   = H(
  0x01 || depth:u8 || left.hash || right.hash || max(left.height, right.height):u64
)
ActorClockRoot               = Branch(0, ...)
ContextDigest                = H(
  0x03 || UTF8("convex-crdt-context/v1") ||
  CausalScopeV1 ||
  ActorClockRoot.hash || ActorClockRoot.height:u64
)
CausalContextRootV1          = "cc1_" || lowercaseHex(ContextDigest)
```

The trie is canonical: actor leaves are distinct, absent branches use `Empty`, and internal maximum
height is derived rather than supplied. The fixed-width causal-scope binding prevents a valid actor-clock root
from becoming a context for another field or epoch.

`Empty(depth)` has 129 independent values for depths `0..128`; production code precomputes them.
The full-depth hash is normative. Physical storage is the exact compressed
`ClockPatriciaNodeV1` grammar:

```text
PatriciaLeafBytes = UTF8("convex-crdt/clock-patricia-leaf/v1\0") ||
                    actor[16] || counter:u64_be || terminalHeight:u64_be
PatriciaBranchBytes = UTF8("convex-crdt/clock-patricia-branch/v1\0") ||
                      divergenceBit:u8 || prefixByteLength:u8 || maskedCommonPrefix ||
                      leftNodeRef[32] || leftSparseHash[32] || leftMaximumHeight:u64_be ||
                      rightNodeRef[32] || rightSparseHash[32] || rightMaximumHeight:u64_be
PatriciaNodeRef = SHA256(UTF8("convex-crdt/clock-patricia-node-ref/v1\0") ||
                         byteLength:u32_be || PatriciaNodeBytes)
```

The divergence bit is `0..127`, prefix length is exactly `ceil(divergenceBit / 8)`, unused low bits
of the last prefix byte are zero, and both children are nonempty. Each child summary is its exact
normative sparse subtree at `divergenceBit + 1`; a branch reconstructs its divergence node then
lifts through every omitted unary level with the precomputed `Empty` ladder. Newly published nodes
decode to exhaustion and verify their own ref, canonical prefix, child summaries, derived maximum
height, and reconstructed sparse hash. A point update reads only the physical Patricia paths of the
changed actors and writes only new verified nodes absent from the old store; it still performs no
more than 129 semantic hashes per changed actor.

The manifest-listed durability fixture derives one physical node for one actor, 8,191 nodes and a
maximum path of 17 for 4,096 deterministic actors, and exactly 136 distinct old-path reads plus 136
new physical writes for its 64-actor receipt. The separate semantic-hash ceiling is 8,256. Insertion
order reproduces the same normative root. Independent subjects reject corrupt bytes, fake child
summaries, and a subject that reports 129 physical rows per changed actor. Real Convex document
metering remains separately gated.

The admitted group's `causalHeight` is derived as the retained author context's maximum terminal
height plus one. It is never decoded from or supplied alongside the group. A maximum predecessor of
`u64::MAX` deterministically returns `limitExceeded` with zero writes; wraparound, saturation, and
JavaScript-number narrowing are invalid. The same fixture executes ordinary derivation, the exact
overflow boundary, and a mutant caller-supplied height rejection in both languages.

### Known-root admission

A context root is admissible only when it is already registered for that lineage/epoch by the
engine, or is derived from earlier members of the same bounded atomic bundle. A bare unknown hash is
not a proof and creates no hosted pending group. A client with unhosted work pushes prerequisites in
bounded bundles; the host advances its context root incrementally, and later authoring uses the
known root returned by pull.

Consequently, an already-known root may contain 65, 4096, or more actor leaves while a new group
still carries one fixed-width root. This does not imply that a previously unknown million-actor
join can be uploaded and verified in one transaction.

### Hosted write-set constraint

The logical context root does not ratify one mutable field-head row. If every applied group patches
one shared root pointer, independent writers to that field conflict on the same Convex document. A
per-actor chain row removes that particular shared write but does not solve root publication:
mutable Merkle ancestors still share an upper spine, while deriving an exact root by reading every
actor shard makes the transaction depend on every concurrent writer.

The selected v1 component-native design therefore publishes immutable context/state branch results into one
commit-ordered feed entry per field and outer bundle, while each replica folds that feed into its own
mutable accumulator. A group admission writes its compact terminal group row and capsule, immutable context and
state nodes, actor-local guard, submitting replica accumulator, optional ahead record, and outer
settlement. It does not patch the field row, another replica, a global root pointer, or a shared
Merkle spine. Equal canonical node hashes may be stored under different physical component ids;
deduplication is a read/packing optimization and never a unique-index write dependency.

Each feed entry stores `committedAt: ctx.db.vars.commitTs` and retains members in official handler
order. `_creationTime` is prohibited as a feed watermark because Convex assigns it at function start
and explicitly does not guarantee commit order. A durable native pagination cursor is likewise
prohibited. The resolved commit timestamp is strictly increasing; the invariant that one outer
bundle writes at most one entry per field makes it a unique position within that field feed.

A replica receipt folds bounded entries into only `(replica, field)`, joining concurrent branch
roots canonically. Its confirmed prefix is:

```text
FeedPrefixV1 {
  lineage, epoch, throughCommitTs: null | CommitTs, entryCount,
  prefixDigest, contextRoot, stateRoot, pageDirectoryRoot, orderDirectoryRoot
}
```

Genesis uses null commit timestamp, zero count, the lineage/epoch-bound empty context, and the exact
empty state/directory `NodeRefV1` values specified in `DESIGN.md`. A read of an empty feed captures a
null upper timestamp. The prefix digest uses the exact genesis, entry, and step domains and canonical
integer widths specified there; physical component ids, creation times, lookup hints, diagnostics,
and transport cursors are excluded. It chains every entry's resolved commit timestamp, outer bundle,
ordered terminal members and dispositions, and capsule digest. Receipt always begins at the component-owned confirmed
prefix and re-queries the first contiguous entries through a fixed inclusive upper commit timestamp.
It derives the count, digest, and roots; no caller-supplied start, root, or metric is authority.
Every terminal entry advances `throughCommitTs`, `entryCount`, and `prefixDigest`. Rejection may
leave context and merge-state roots unchanged; an applied semantic no-op advances context but may
leave merge-state roots unchanged.

The replica row keeps that confirmed prefix separate from possibly-ahead working roots. A submitting
replica may already contain its own new group; `crdtReplicaAhead` makes crossing that feed member
idempotent in the working roots, but the confirmed prefix still folds the entry in order. A
checkpoint is publishable only when the accumulator has no ahead members, so it represents one exact
feed prefix and can be selected by `throughCommitTs` without a field-head patch. A fresh replica
installs the greatest proven prefix, then consumes the tail. `crdtContextPublications` are author
bases, never delivery-prefix certificates. Restore alone patches field lifecycle/epoch and therefore
intentionally conflicts with an old-epoch admission.

This accepted logical contract executes in manifest-listed `hosted/native-component.json` with
exact read/write sets, deterministic node/hash/page meters, duplicate and retry paths, and mutants
that introduce a shared field head, append counter, `_creationTime` watermark, durable native cursor,
mutable upper spine, all-actor read, trusted
client root, or row-per-candidate scan. That is reference-contract evidence, not real Convex credit.
Real component tests must still verify transaction conflicts
and bytes/documents read for independent actors editing different containers, the same text,
same-actor and same-replica serialization, multi-field atomic pushes, restore races, root
publication, pull receipt, ahead folding, and checkpoint publication. The sharded-counter analogy
does not prove an exact causal commitment.

The consolidated fixture supplies authored groups, outer-bundle member order, replica receipts,
restore/checkpoint actions, and injected transaction interleavings. It also supplies at least one
source-free retained base: an exact confirmed prefix, its context publication and clock-root node,
its split state/directory/settlement roots, and the canonical immutable nodes/pages reachable from
those roots. Source group bodies and feed entries at or before the base are absent. The correct
subject must fold `(B, U]` and answer the bounded selector from those retained roots alone; rebuilding
from genesis or consulting a pre-base group is a fixture failure.

The subject derives its own logical trace through an instrumented store whose correct interface has
only point lookup, bounded indexed range, complete-`NodeRefV1` node lookup, actor-path update, and
bounded directory/page search. It exposes no collection-wide replica, checkpoint, feed, actor, or
page enumeration. Each point record is
`{ table, key, found, documentsRead, bytesRead }`; each range record is
`{ table, index, lowerExclusive, upperInclusive, limit, documentsRead, bytesRead }`; each node/page
record includes reference, hint/fallback path, bytes read, canonical bytes decoded, records decoded,
and logical hashes. Every attempt derives the exact meter
`{ pointLookups, indexedRangeLookups, documentsRead, bytesRead, canonicalBytesDecoded,
recordsDecoded, immutableNodesRead, immutableNodesWritten, hashesComputed, documentsWritten,
documentsDeleted }`, ordered range records, read keys, and write keys. A caller- or fixture-supplied
`metrics` object is forbidden.

The acceptance subject receives only `initialStore` and `schedule`; fixture-owned expectations are
never visible to it. Each case stores the complete expected attempt trace, final store digest, and
mutant disposition separately:

```text
FeedAcceptanceCase {
  name,
  initialStore: {
    feedEntries, capsules, contextPublications,
    nodes, pages, replicaFields, replicaAhead, checkpoints, settlements
  },
  schedule,
  expected: {
    attempts: [{ outcome, result, accesses, meters, readKeys, writeKeys, after }],
    finalStoreDigest,
    traceHash
  },
  mutants: [{ mode, expectedFailure }]
}
```

Every stored group, capsule, node, and page in `initialStore` carries canonical production bytes;
friendly labels are diagnostics only. A receipt schedule item carries the literal registered claim,
not a page name plus a test-only tamper instruction. Commit scheduling separates insertion of an
unresolved `CommitTs` placeholder from later observation of the resolved stored row. The executor
may not recover a start position, root, metric, or expected result from the schedule. A fixture
without explicit expected attempts and a trace commitment is research input and receives no
acceptance credit even if a model test passes.

The existing in-memory feed model may remain useful for generating research schedules, but it is
not the acceptance subject: it enumerates collections, reconstructs roots from source history, and
uses test-only label-set hashes. The manifested lane must use the instrumented store, the registered
sparse actor-clock trie, decoded production capsules, and canonical normalized pages. Neither a
manifest hash nor cross-language reproduction can promote a synchronized fake oracle.

Hosted base selection independently performs one descending indexed `take(1)` for the latest feed
entry, greatest checkpoint, and greatest confirmed replica prefix in one snapshot. It chooses the
greater prefix `throughCommitTs` as `B`; equal timestamps with unequal complete prefixes are an
invariant failure. Genesis is used only when both prefix sources are absent. `U` is the greater of
the latest feed timestamp and `B.throughCommitTs`; all three absent is the empty genesis cut. This
continues to work when pre-base feed rows are physically absent, and their removal without a
retained base is invalid. Working/ahead roots and context publications are not candidates. The
suffix query is exactly `(B, U]` with `take(bound + 1)`; observing the extra row
returns catch-up with no materialized result. A receipt makes the exact
`{ upperCommitTs, pageEntryCount, entries: [{ entryDigest, capsuleDigests }], result }` claim defined
in `DESIGN.md`; the component re-queries with `take(receiptBound + 1)` and independently derives all
claim fields before writing.

Required workloads are:

- different actors and replicas editing different containers in one field have disjoint mutable
  writes, as do concurrent insertions at distinct boundaries in the same text;
- same actor and same replica attempts intersect only their deliberate guard or accumulator rows;
- same-boundary text inserts commit as independent branches and converge after either receipt order;
- restore intersects the field lifecycle row and excludes every raced old-epoch publication;
- checkpoint publication intersects no ordinary edit and two equivalent checkpoints may coexist;
- an older checkpoint and newer confirmed replica select the replica with three bounded discovery
  reads, while the inverse selects the checkpoint; a base newer than every retained feed row remains
  current, equal-cut disagreement fails, and an all-replica
  enumerator exceeds the access bound;
- an early-start/late-commit feed entry orders by resolved commit timestamp and cannot appear behind
  a consumed cut; a mutant ordered by `_creationTime` silently omits it and fails;
- a causal branch publication is accepted as an author base and rejected as a feed resume base;
- cuts separated only by a rejected entry have equal context/state roots but different commit
  timestamps, counts, and prefix digests; an applied semantic no-op changes context but may retain
  the state roots;
- a fixed one-entry receipt followed by a later append advances through only the claimed upper
  commit timestamp; missing-first, missing-last, extra-entry, reordered-entry, changed-capsule,
  changed-upper, over-bound, and each individually changed result field write nothing even when the
  rest of the claim is self-consistent;
- exact duplicate receipt is a no-op, stale receipt cannot regress, and pull loss plus reopen
  redelivers the same first unconfirmed entry;
- a large retained base with no pre-base source/feed history accepts a bounded future suffix, while
  all-history, all-actor, and all-page mutants fail through unavailable history or derived access
  bounds;
- a push may atomically publish one complete base and remove one older dominated feed entry, while
  crash-before-publication changes neither, response loss exposes both, and exact retry writes
  nothing. Separate settlements survive, a lagging replica installs the new base, a revision still
  restores from its pinned older base, and an entry beyond or unresolved by the base is not removed;
- two ahead groups cannot leak the later group into the earlier confirmed prefix, and no checkpoint
  publishes until confirmed and working roots coincide with an empty ahead set;
- exact retry reads the terminal group identity and writes nothing, while changed bytes conflict
  before state/page writes;
- one outer bundle spanning fields preserves official member order and rolls back every field on a
  later failure;
- provisional-lineage mapping races, retirement tombstones, and acknowledgement deletion preserve
  their separately registered precedence; and
- 4,096-actor replica roots, every feed-page boundary, own-ahead folding, unacknowledged pull then
  authoring, duplicate receipt, loss/reopen, rejected feed membership, and checkpoint-plus-tail from
  genesis all reproduce identical roots.

The physical-page lane reuses the production-codec workload rather than creating a third hosted
fixture. It must execute real normalized page bytes at 16, 32, 64, and 128 KiB targets; validate
directory offsets, restart points, digests, lazy bounded search, `PriorityKeyV1` byte ordering,
interval-packed marks, and exact root invariance; and kill a decoder that materializes the entire
page or returns the first priority row without eligibility filtering.

That lane compares the rejected universal fact-row and page-only alternatives with the selected
packed-plus-root-bound-aggregate graph using identical authored bytes. Each target executes:

- register/map candidate histories of 1, 64, 4,096, and a many-page single-key history, with the
  highest priorities hidden, retracted, owner-inactive, and—where applicable—cycle-suppressed;
- single-scalar typing, sustained typing, a 32,768-scalar insertion, and concurrent same/distinct-
  anchor text edits over 10K, 100K, and 1M scalar states, reading 64-, 256-, and 2,048-scalar
  viewports at the beginning, middle, and end;
- wide and deep sequence/tree histories, concurrent repeated moves, losing-placement anchors,
  retract/reveal, disjoint and overlapping cycles, bounded parent-scoped child pages, and
  direct-child viewports;
- visibility of groups contributing 1, 64, and 256 operations, including one long text run, plus
  frozen set/map coverage at 4,096 and atomic rejection at 4,097;
- inserts immediately before, at, and after every page boundary, every delivery permutation,
  duplicate delivery, reopen, and splits whose canonical roots may not depend on insertion order;
- source-free bases whose feed rows at or before the base and source group bodies are physically
  absent, with suffixes of 0, 1, the fold bound, and bound plus one containing rejected, applied
  semantic-no-op, and applied-value entries; and
- concurrent real component transactions for different actors/containers, different actors on the
  same text and anchor, intentional same-actor and same-replica serialization, restore/edit races,
  app-row authorization changes, and explicit app-owned projection writes.

Every deterministic subject reports the registered hosted meter plus ordered point/range/node
accesses and write keys. The real Convex 1.45 lane additionally records `getDocumentSize` for every
written shape, before/after transaction `bytesRead`, `bytesWritten`, `documentsRead`,
`documentsWritten`, and database-query consumption, and log-stream `occ_info` retry evidence. A
local wall-clock or caller-supplied byte count is not a platform measurement. Acceptance requires
exact materialized values, semantic roots, page/directory roots for the selected codec, and access
traces—not assertions inferred from case names. Page targets may produce different candidate
directory roots during comparison, but each target must converge across delivery orders; only the
measured winner may become the fixed production codec.

Required physical-layout mutants use one Convex row per normalized fact or text scalar, scan a
priority range or return its first row without eligibility, decode a whole page for one selector,
copy a 128 KiB hot leaf for each edit, split pages from occupancy/insertion history, pair a new
state root with a stale aggregate root, patch a mutable winner/order/root row, recompute frozen
coverage, update only a currently winning visibility candidate, drop losing topology, rebuild a
whole field/tree for one operation, put a physical id in a root, deduplicate through a unique write
lookup, fail on duplicate node count, read source/pre-base history, or return a truncated value
instead of catch-up. Each mutant must fail by wrong roots/results, unavailable data, an exact access
bound, or measured transaction/OCC amplification.

### Actor-chain and permanent-gap law

One actor has one linear applied history. A new group must use a counter greater than the host's
actor component and its author context must contain exactly that hosted component. Admission order
is:

1. exact settlement and owner classification reproduces or conflicts before any causal check;
2. the authored context root must be known or derived from earlier canonical members of this
   bundle; an unknown root is the nonterminal missing-context private abort above and creates no
   settlement;
3. `counter <= hostThrough` is a sealed counter/gap and settles under `invalidGroup` with the
   bounded candidate cause `actorGapSealed`;
4. `authorThrough < hostThrough`, including absent author with a present host component, is a
   same-actor fork and settles under `invalidGroup` with cause `actorChainFork`;
5. `authorThrough > hostThrough`, including present author with an absent host component, is
   impossible after a valid known-root proof and takes the nonterminal missing-context/invariant
   path without a settlement; and
6. otherwise the group may advance the actor component to its counter.

Applying counter `N` permanently seals every absent lower counter. Exact applied/rejected retries
were classified by settlement before this rule and continue to reproduce.

The local scheduler may pipeline a same-actor or cross-actor dependent after every locally produced
causal prerequisite has been durably submitted earlier in topological order; a terminal/pulled
context is immediately eligible. This removes receipt-per-edge latency without making submission a
verdict. A raced child still OCC-retries or private-aborts with zero hosted writes until its
prerequisite makes the root known, then parks after one abort until progress rather than spinning.
Fixtures execute submission, settlement, receipt, concurrent delivery, lost response, reopen, and
exact retry as distinct states; the readable fixture's former logical dependency keys are not proof
of this opaque-root production ordering.

Given that invariant, exact membership of group `(actor, counter)` in context `C` is:

```text
settlement(actor, counter) == applied && counter <= C.clock[actor]
```

The settlement conjunct is mandatory: rejected counters and permanent gaps below the clock remain
excluded. A counter-only implementation is invalid.

## Restore origin

A revision pins the field's immutable normalized semantic root and causal context root. Restore
switches to those roots as the new epoch origin through copy-on-write references; it does not infer
membership from an epoch label or a frontier name.

For an old group, membership in the restore origin uses the same settlement-plus-clock predicate.
Thus an applied ancestor is included, while a rejected lower counter, an absent sealed gap, an
applied later sibling, and an applied actor absent from the revision context are excluded. New-epoch
groups order after the origin's maximum height without rewriting old operation identities.

Old settlements remain identity currency across restore: an exact retry reproduces, a changed body
conflicts, and only a previously unseen old-epoch group is classified `staleEpoch`.

## Exact implicit-retraction admission

`set.retract` and `map.retract` derive complete active matching coverage from the committed author
context plus earlier ordinals in the same atomic group. Coverage is frozen as exact contribution
ids. It is never recomputed from current visibility, the displayed map winner, direct heads, or a
later checkpoint.

A causal-context predicate alone cannot make this work fixed-cost. Actor-local visibility permits
arbitrary overlapping historical subsets, while a committed group must expose exact state
immediately; hosted replay has no pending semantic group, queries cannot write missing cache pages,
and Embedded schedules no maintenance. V1 therefore admits only coverage fully derived and written
inside the atomic settlement:

```text
implicit coverage ids per operation = 4,096
coverage/reference ids per group    = 8,192
coverage/reference ids per push     = 16,384
```

The decoder/interpreter checks all earlier byte, operation, container, row, and write limits as
well. At 4096 the operation succeeds and stores every edge; at 4097 the complete group/bundle
settles `limitExceeded` and stores no partial coverage or semantic effect. These are per-atomic-work
limits, not a whole-document size limit.

Scalability is horizontal: applications distribute independently mutable content across fields,
rows, blocks, containers, and keys, while every atomic operation remains finite. The engine does not
offer a selective-tag retraction or caller-selected-dependency escape hatch.

## Stable-token lower bound

Public stable tokens can be persisted outside Embedded without registration. Full normalization
must therefore retain:

- every sequence/tree insert and move position identity, predecessor/parent, priority, and fallback
  provenance, including losing, hidden, retracted, and cycle-suppressed placements;
- every text scalar identity and ordering/boundary topology, including retracted scalars; and
- dormant dynamic-container identity and owner links while visibility can revive them.

Runs, bitmaps, sparse indexes, and shared chunks may pack these facts. The identities may not be
deleted, translated, or rebased under the current semantics. Retention-root registration can pin
additional application state but cannot weaken an unregistered token's validity.

## Active-epoch removal prohibition

Automatic push-time work may:

- publish or advance a full normalized checkpoint;
- publish a known canonical context root; and
- remove the one redundant superseded checkpoint record already permitted by
  `law:fold-single-removal` when it is unshared and unpinned; or
- instead remove one hosted feed entry at or before a retained self-contained
  `FullFoldBaseV1` for the same field and epoch. Every base root and every separate member
  settlement must still resolve, the base must contain no ahead member, and pull must install the
  greatest complete base before exposing its tail; or
- instead remove one redundant native physical node row when required push/checkpoint work already
  read or created two rows with the same complete `NodeRefV1` under the registered node-content
  hash, byte-identical canonical bytes, and
  one verified survivor. It performs no duplicate scan. Semantic roots, directories, children, and
  pins address `NodeRefV1` rather than either physical row id; a stale physical hint falls back to
  `take(1)` on the non-unique complete-`NodeRefV1` index. Duplicate count is not a read failure.

Separately, the same push replaces the logical versions its bounded COW already touches. Each
physical version is keyed by
`(lineageKey, ownerEpoch, logicalNodeKey, fromCommitTs)` with an exclusive
`throughCommitTs` and a present replacement or tombstone. One coalesced field-feed row is the only
published state cut for an outer transaction; all official members fold in memory and only their
final logical-node versions persist, so no member ordinal participates in physical lifetime.
Before replacement, an indexed range reads the first checkpoint or root-pin cut at or after the
old current version's `fromCommitTs`. All committed cuts precede the writing transaction's strictly
later commit timestamp, so absence proves no retained cut can fall in the old version's interval.
The transaction may then delete the old row and insert its replacement without ever comparing or
serializing unresolved `db.vars.commitTs`; a concurrent pin insertion conflicts with the range
read. If a cut exists, the old version is closed and retained instead. A revision created in the
same transaction captures the final coalesced post-state and therefore pins the replacement, not an
intermediate member or the old version. Fresh logical keys create current semantic state and no
closed garbage. Pinned rows on one key cannot block another key because there is no global closed-
row sweep or cursor.

`logicalNodeKey` is `LogicalNodeKeyV1`, not a hash of `NodeRefV1`. Its exact grammar is the root
hash `SHA256(UTF8("convex-crdt/logical-node-root/v1\0") || scopeKind:u8 || scope ||
rootRole:u8)` and child hash
`SHA256(UTF8("convex-crdt/logical-node-child/v1\0") || parentKey[32] || edgeKind:u8 ||
selectorLength:u16_be || selector)`. Root roles are clock and settlement under `CausalScopeV1`,
and state, page-directory, or order-directory under `StateScopeV1`. Child edge kinds are closed to fixed-field,
radix-child, canonically keyed entry, and value-chunk occurrence with the byte grammars in
`law:crdt-logical-node-key`. Every node codec exposes selectors alongside decoded refs; page rank,
array ordinal, physical id, and content ref alone are forbidden selectors. Consequently two slots
with the same content ref remain independently removable. The lineage-qualified `by_ref` index is
only verified content lookup; lifetime/pin/removal queries use `by_logical_version`.
That range selects the greatest `fromCommitTs <= cut` and verifies its exclusive upper bound;
multiple retained intervals for one hot key remain separate rows, and owner removal deletes only
the exact `(logicalNodeKey, fromCommitTs)` version selected for its cut.

Revision removal uses its existing explicit paged contract: visibility is removed first, while a
private removal-owned `{ root, cut, traversalPosition }` survives until bounded retries visit that
revision root's logical keys, recheck remaining cuts, and delete newly unpinned versions.
Superseded-epoch `crdt.remove` owns active-origin cleanup the same way. Current versions and pinned
intervals remain. This bounded physical-version
reclamation is not semantic causal GC and is not one of the mutually exclusive one-record fold
choices above.

`traversalPosition` is a postorder stack of
`{ logicalNodeKey[32], node:NodeRefV1, nextChild:u16 }`. Reopen selects the exact logical version at
the retiring cut, completely decodes its child selector/ref pairs, and rejects a child cursor beyond
the decoded count or a stack beyond 528 frames. The bound is 520 PageTree routing frames plus eight
fixed root/directory/family/value-occurrence frames; child count is codec-bounded at 65,535 rather
than assumed binary. A parent and the removal-owned root pin remain until all descendants complete.
The shared fixture executes a 128-child node, actual 528-deep acceptance and 529 rejection,
postorder crash/reopen, and two logical keys carrying the same `NodeRefV1`. Its 64-node batch trace
derives 64 logical-version reads, 64 current-version reads, zero returned checkpoint-pin documents,
64 returned root-pin documents, one cursor read, no more than 33 deletes, and one cursor write.
It also range-selects one hot key across two historical intervals plus current state, removes one
owner only, and kills a logical-key-only historical map.

It may not remove an active epoch's normalized semantic fact, settlement,
visibility capsule, frozen coverage edge, stable topology, dynamic owner state, revision, document,
or local outbox record. No timer, scheduler, lease expiry, replica inactivity, or checkpoint creation
changes that rule.

There is no hosted source envelope to delete: persisting one is a storage-contract violation. The
request body remains owned by the local outbox until terminal receipt and is never subject to hosted
checkpoint folding. This removes the former proposed source-envelope exception to
`law:fold-single-removal`; that law continues to govern only one superseded checkpoint, one feed
entry dominated by a complete retained base, or one verified duplicate physical node. The choices
are mutually exclusive in one fold. The feed choice point-reads the exact candidate row already in
the push/fold read set and deletes only that row; checkpoint publication and deletion commit
atomically, so a crash exposes both or neither. Feed membership uses semantic group ids and the
schema stores no group-to-feed physical id, so the fold neither follows nor patches a group row.
Group capsules, separate settlements, and the retained self-contained base are the authority a
lagging replica or restore consumes.

`rev.remove` releases only that revision's pins; shared checkpoint chunks remain. `crdt.remove` may
remove a superseded epoch only through its explicit paged command and must respect revision pins.
Neither operation advances an actor, visibility, replica, or stable-token horizon. Removal of the
detached current epoch retains the existing lineage-tombstone and exact-settlement precedence.

V1 deliberately has no destructive active-epoch causal GC, actor/session retirement, token expiry,
or collapsed-frontier admission. Obsolete unpinned physical logical-node versions are reclaimed by
the bounded interval proof above; the irreducible actor, settlement, visibility, and stable-token ledgers
remain for the lifetime of a retained lineage; the canonical-context solution does not depend on a
future retirement proof.

## Executable reference proof

Independent TypeScript and Rust lanes strictly decode the manifest-listed fixtures and prove:

- exact context-root bytes, including lineage, epoch, actor counters, and maximum height;
- admission of a known 65-head context and distinct forged/unknown-root outcomes;
- actor-chain, sealed-gap precedence, and rejected/gap membership;
- restore included/excluded membership;
- exact implicit coverage at 4096 and atomic `limitExceeded` at 4097;
- frozen hidden/concurrent coverage after reopening with source bodies unavailable; and
- retention of losing sequence, retracted text, and tree fallback tokens.

Required mutants omit settlement from membership, make the coverage bound exclusive, ignore
maximum height or lineage, trust an unknown root, recompute frozen coverage from current state, or
drop nonwinning stable topology.

The fixture keeps only canonical actor-run root vectors and source-free artifact metadata compact.
Coverage boundaries are not supplied as counts: each lane authors real contribution operations,
derives selector coverage by walking normalized facts, and checks atomic rollback. Actor runs remain
fixture notation for root-byte parity, not a production wire encoding; the 65-head admission case is
also derived incrementally from settled groups by the integrated subject.
