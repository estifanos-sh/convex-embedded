# Version 1 resource limits

[`limits.json`](./limits.json) is the machine-readable budget for the v1 decoder and merge engine.
Every entry under its top-level `limits` object is a ratified v1 admission or work bound; only the
separately named `legacyOracleLimits` object is nonnormative. These limits are
protocol safety bounds, not application retention policy. Crossing
one rejects the complete hosted application bundle with the failing member's closed `limitExceeded`
disposition and otherwise-valid siblings `bundleRejected`; it never applies a group, application, or
operation prefix, silently drops an operation, schedules maintenance, advances a
visibility fact lifetime, or collects history.

The TypeScript and Rust test codecs and stateful subjects return the closed `limitExceeded` outcome
from the same limits. They are conformance infrastructure, not production exports or production
merge engines; parity between test oracles does not by itself integrate these meters into the
hosted push path or client bindings.

`limitExceeded` is reserved for ratified deterministic meters. An established group identity that
fails another exact semantic decoder/validator rule uses terminal `invalidGroup`; its exact typed
failure is a bounded reported `cause`, not durable settlement data. Raw framing that cannot establish
an identity creates no group row.

## Convex envelope

The project currently installs Convex 1.45.0. The current official limits are:

- a Convex document and any nested value are limited to 1 MiB;
- an array has at most 8,192 elements, an object at most 1,024 entries, and values at most 16 levels
  of nesting;
- function arguments, function return values, transaction reads, and transaction writes are each
  limited to 16 MiB;
- query and mutation user code has a one-second execution limit.

Sources: [Convex production limits](https://docs.convex.dev/production/state/limits),
[Convex data types](https://docs.convex.dev/database/types), and
[Convex validation](https://docs.convex.dev/functions/validation).

The existing Embedded compatibility envelope admits at most 1 MiB of total CRDT payload in one
push. `limits.json` records `rawPushCrdtBytes`, the ratified 256 KiB codec-one raw-group admission
cap, and related batch numbers for the current readable test codec and manifest-listed
production-body contract. The structural `CGRP/v1` prelude still admits every matching
`declaredBytes` value from 75 through the full `u32` range, including 262,145, so identity bytes and
existing-settlement/owner/fingerprint precedence can be read without proportional body allocation.
Complete `CBND/v1` admission rejects an unseen 262,145-byte claim as context-free `limitExceeded`
before durable identity admission and writes no group, actor, feed, or settlement row. Structural
validity alone is not permission to spend that work in Convex.

The 1 MiB push ceiling is intentionally far below Convex's 16 MiB argument limit. Function argument
bytes and transaction `bytesWritten` are separate platform meters and must never be subtracted from
one synthetic 16 MiB pool. `CBND/v1` fixes the custom-CRDT sub-frame overhead exactly, but native
Convex values outside it still require real adapter measurement; the old 8 MiB planned-write figure
is retained only under `legacyOracleLimits`. Arithmetic headroom is not permission to read or write an
unbounded checkpoint: hosted code must meter the actual independent transaction limits and retain
headroom for settlement/index rows, one bounded checkpoint page, return data, and representation
overhead.

The ratified 256 KiB raw-group admission ceiling fits below the 1 MiB document limit even with row
metadata. Manifest-listed independent decoders execute the exact limit and next byte from complete
member bytes; wiring the same check into the production batch adapter remains gated.
Blob or checkpoint chunks still need their own smaller storage-row budget; this protocol does not
redefine the existing storage chunk size.

## Decoded group bounds

The readable and production reference decoders enforce the applicable entries while constructing
or immediately validating one decoded group. The table is the exact v1 semantic limit contract;
test-label-only rows say so explicitly and do not enter production bytes:

| Limit                                |                 Maximum | Reason                                                                                                     |
| ------------------------------------ | ----------------------: | ---------------------------------------------------------------------------------------------------------- |
| Operations per group                 |                     256 | Bounds the atomic validation/apply loop.                                                                   |
| Readable dependency labels per group |                      64 | `dependencyGroupIdsPerGroup`; bounds only legacy `CCRD/v1` oracle traversal, never production admission.   |
| Containers touched                   |                      64 | Bounds atomic multi-container work and matches the current revision field envelope.                        |
| Readable-test actor UTF-8 bytes      |                      64 | Applies only to semantic labels in the test codec; production actors are exactly 16 raw bytes.             |
| Readable-test identifier UTF-8 bytes |                     128 | Applies only to test-codec string ids; production causal ids are fixed at 24, 25, or 27 raw bytes.         |
| Map/object key UTF-8 bytes           |                   1,024 | Bounds current-oracle variable-key decoding. CRDT Unicode keys do not inherit Convex object-field grammar. |
| Counter and epoch                    | unsigned 64-bit maximum | Gives exact multilingual arithmetic and bounded identity strings.                                          |
| Integer decimal digits               |                      78 | Bounds exact integer parsing to roughly a 256-bit work envelope without changing decimal semantics.        |
| Integer magnitude                    |                32 bytes | Enforces the exact unsigned magnitude bound after the independent decimal-syntax guard.                    |
| Canonical value nesting              |                      16 | Matches Convex's nesting ceiling and bounds recursive walkers.                                             |
| Array items                          |                   8,192 | Matches Convex's array ceiling.                                                                            |
| Object entries                       |                   1,024 | Matches Convex's object ceiling.                                                                           |
| Canonical value nodes per group      |                   8,193 | Allows one maximum-size array plus its root while bounding aggregate traversal.                            |
| Authored content per group           |                 256 KiB | Bounds decoded string/byte/reference memory even before the raw codec exists.                              |
| Decoded bytes in one value           |                 192 KiB | Leaves room for group metadata beneath the 256 KiB group envelope.                                         |
| Text scalars per operation and group |                  32,768 | Bounds Unicode scalar expansion and text identity creation.                                                |
| Referenced ids per operation         |                   4,096 | Bounds one explicit text mark/retract or analogous multi-id loop.                                          |
| Referenced ids per group             |                   8,192 | Prevents 256 individually bounded operations from multiplying work.                                        |

The production prelude carries one fixed `authorContextRoot[32]` and no dependency count or array.
The readable codec retains at most 64 dependency labels as current-oracle notation only. A field
root address is the fixed byte `00` and contributes no variable-length name to a workload meter.

The 64-container row is the ratified per-group limit, not permission to touch
`groupsPerPush × 64` containers. The ratified `CBND/v1` decoder also derives one aggregate
distinct-lineage set from the complete member bytes and rejects member metadata or caller-supplied
metrics as an alternate source of truth. The hosted workload adapter must analogously
derive its aggregate distinct-container set by recursively walking every decoded member and nested
value. The manifest-listed production-body workload subject executes the exact limit of 64; it does
not prove that the still-unimplemented real Convex adapter meters it correctly.

In the readable test codec, an identifier is every actor id, group id, dependency group id,
operation id, container id, element/node id, position id, text scalar id, visibility group id,
dynamic-container owner operation, and canonical container-reference id. Its two UTF-8 limits do
not apply to the production identity representation. Production actor, group, operation, and
encoded scalar identities are exactly 16, 24, 25, and 27 bytes; nominal container/element/node/
position ids share the 25-byte operation encoding without sharing a type. Map keys and canonical
object keys remain variable strings under their applicable separate bounds.

Value depth is zero for a scalar. Entering an array or object adds one, so a scalar wrapped in 16
arrays is valid and a seventeenth wrapper is not. Container-reference values are scalar.

`canonicalValueNodesPerGroup` counts each tagged canonical value once, including array/object roots
and their descendants. It does not count object entry records separately.

`referencedIdsPerOperation` counts every item in text `scalarIds` and analogous future
multi-id fields. The group total is the sum of those occurrences, including duplicates if a future
wire version permits them. Current semantic validation separately rejects duplicate entries where
the operation requires uniqueness.

Text length counts Unicode scalar values, never UTF-16 code units. The group total is the sum of all
`textInsert.text` scalar lengths.

### Authored-content byte accounting

This is a deterministic decoded-memory budget, not a substitute for canonical wire length. Sum:

- in the readable test codec, the UTF-8 length of every string occurrence, including readable actor
  and identity labels; in a production codec, the exact fixed byte width of every causal identity;
- the UTF-8 length of each genuinely variable string occurrence, including keys, text, and decimal
  spellings;
- the decoded byte length of a canonical `bytes` value;
- eight bytes for a canonical float and one byte for a boolean;
- recursively, all array items and every object key and value.

Tagged operation/type/kind discriminators and array/object structural overhead count only in the raw
codec budget. Repeated strings count repeatedly. This intentionally simple upper-work proxy is
portable across Rust, TypeScript, and future languages.

## Stateful work meters

These limits depend on engine state rather than one decoded value:

| Limit                         |                 Maximum | Required behavior                                                                  |
| ----------------------------- | ----------------------: | ---------------------------------------------------------------------------------- |
| Causal height                 | unsigned 64-bit maximum | Store exact height; never recursively recompute the full history.                  |
| Each order-measure component  | unsigned 64-bit maximum | Reject checked aggregate overflow before any order-topology write.                 |
| Tree cycle steps per delivery |                   4,096 | Bound selected/fallback position inspection; do not fall back to a full-tree scan. |

An implementation may use less work because of indexes or incremental state, but it may not accept
an input whose accepted semantic meter exceeds a ratified shared maximum. Tree resolution retains its
no-partial-state requirement.

`limits.json` registers a dynamic-container owner-depth maximum of 64, and the binding/order
fixtures derive the exact 64/65 outcomes from the unique immutable publication chain. It counts the
root's dynamic child as one. Creating a container at depth 65 rejects
the complete group with `limitExceeded`. The meter is semantic state admission, not a caller-supplied
owner-path length: production bodies carry no owner path. Tree parent depth remains governed by tree
work and does not consume this composition bound. The materialized-change channel relies on this
maximum to report a complete owner path without an unbounded ancestor walk.

`limits.json.legacyOracleLimits` is a distinctly nonnormative compatibility namespace for the old
readable dependency-array oracle. It contains `pendingGroupsPerField`,
`dependencyActivationsPerDelivery`, `plannedNormalizedRowsPerPush`, and
`plannedNormalizedWriteBytesPerPush` only so current-oracle tests remain reproducible. None is a
codec-one production limit: root-only admission stores no waiting graph, and immutable family pages
replace the abandoned row-per-operation write plan. Production code must never consult that
namespace.

## Codec-enforced bounds

The normalized encoder has two additional ratified exact byte meters:

| Limit                         | Maximum | Required behavior                                                                                                                       |
| ----------------------------- | ------: | --------------------------------------------------------------------------------------------------------------------------------------- |
| Encoded owner paths per group |  64 KiB | Sum each container path from `segmentCount` through its final segment; reject the next byte before cross-record publication validation. |
| Complete normalized capsule   | 576 KiB | Count from the capsule domain through the final frame; reject byte 589,825 before hashing or retaining a row.                           |

These are not authored-body estimates or measurements of Convex serialization. The capsule limit
is above the exact 564,909-byte conservative derivation from all earlier meters and below Convex's
independent 1 MiB document ceiling. The derivation, exact boundary construction, one-over cases,
NodeRef recomputation, and invalid precedence run independently in TypeScript and Rust through the
manifest-listed `maintenance/normalized-capsule-v1.json` fixture.

`rawGroupBytes` is enforced by the readable test TypeScript and Rust byte decoders before either reads the
magic or any declared field. Its exact 256 KiB boundary and one-over input execute in both language
lanes, and the TypeScript proof also runs in Chromium. Declared operation, collection,
owner-path, and byte-value counts are checked before their proportional decode loops or collection
allocations. Rust also applies the per-operation reference-list count before allocating that list;
TypeScript first bounds it by the remaining frame and applies the ratified reference count in the
decoded-group meter after constructing the list. Selected strings with an explicit field limit are
length-checked before UTF-8 decoding in TypeScript. Rust identifier/key lengths and the remaining
TypeScript identifier/key lengths are enforced by the decoded-group meter after their strings are
decoded, while the 256 KiB raw-group ceiling bounds those allocations. A production decoder must
move every ratified string and reference-list bound before its proportional allocation.
`JSON.stringify` length is not canonical group length and is not a valid proxy.

Those current-oracle checks are not the ratified production `CGRP/v1` structural reader. The
ratified prelude fixture reader consumes one exact raw `authorContextRoot[32]` and admits a declared
length of 262,145 while retaining the hard operation count `1..256`. Complete codec-one admission
then rejects that member under the separately ratified 262,144-byte raw-group ceiling before
proportional body allocation. This separation preserves the structural `u32` grammar without
making it a workload budget.

`rawPushCrdtBytes` executes in the production-body contract. The exact ratified `CBND/v1` CRDT
sub-bundle frames complete group bytes and structured final or provisional field-lineage tuples;
independent TypeScript and Rust subjects derive the exact fixed
`FieldLineageKeyV1` and 40-byte `CausalScopeV1`; production obtains that tuple from its authorized
registry and never accepts a caller-supplied key.
That adapter derives aggregate counts by walking the bytes and nested values; it is not the hosted
merge engine or Convex admission path. A production raw push codec must still:

1. enforce the ratified per-group and aggregate raw-byte ceilings before allocating proportional
   decoded structures;
2. bound declared lengths before allocation and validate the complete frame length;
3. compute the canonical digest from the exact framed bytes;
4. make raw `limitExceeded`, retry, and same-identity/different-bytes outcomes executable in the
   shared transition and invalid corpora; and
5. bound distinct container touches across the complete bundle so the ratified per-group 64-container limit
   cannot multiply by `groupsPerPush`.

The `groupsPerPush` count likewise remains a transport-adapter check rather than a `Group` decoder
check. Numeric boundary arithmetic for both push limits is not evidence that a batch rejects
atomically.

Raw framing must settle the ordering between an oversized attempt and an already settled identity.
The design requirement is that known identical bytes reproduce their settlement and known different
bytes remain `identityConflict`; a new oversized identity is `limitExceeded`. The codec must expose
enough bounded framing information to make that decision without decoding or retaining the
oversized body.

## Current executability and review status

The Web-API-only TypeScript vectors execute unchanged in Node and Chromium. The independent Rust
reference codec covers raw group bytes, hostile declared counts, nesting/content/node/text
aggregates, and the same exact/one-over outcomes. Both stateful reference subjects execute the legacy
durable rejection of pending entry 4,097 and atomic tree rejection: a 90-node chain performs 4,095
selected-parent inspections, while adding node 91 would perform 4,186 and publishes nothing. The
TypeScript subject additionally proves activation of exactly 4,096 pending groups. Those two pending
claims consume only `legacyOracleLimits` and describe the readable oracle, not the hosted design.
Re-delivery of an identified
stateful rejection returns the same rejected settlement.

An activation one-over fixture is structurally unreachable in the current single-field subject:
the legacy pending-field and activation limits are both 4,096, so a delivery cannot discover 4,097 pending
groups without an earlier pending-limit rejection. The hosted replacement has no activation meter;
its future multi-field push adapter instead needs aggregate member, context-root, field, and container
meters. Causal height remains arithmetic-only. `rawPushCrdtBytes`, `groupsPerPush`, and aggregate
distinct containers now execute in the manifest-listed production-body/`CBND/v1` reference
adapters; the hosted batch adapter still does not exist.

Production enforcement remains absent in both languages. Neither reference subject is the future
merge engine, and neither codec is wired to the Convex raw-push admission path. The manifest-listed
production-body/`CBND/v1` subjects execute `rawPushCrdtBytes`, `groupsPerPush`, and aggregate
distinct containers from actual member bytes rather than caller-supplied arithmetic. Hosted
causal-height derivation from the resolved `authorContextRoot` maximum remains an implementation
gate, and the reference adapter is not evidence of hosted atomic batch rejection or bounded causal
computation.

Some maximums come directly from the platform or compatibility envelope and the rest are selected
v1 protocol bounds. `groupsPerPush=256`, `containersTouchedPerGroup=64`,
`distinctContainersPerPush=64`, unsigned-64 epochs/heights, 78 integer digits, the 4,096/8,192
reference budgets, and the tree work meter are all ratified. Benchmarks may motivate a future
protocol version but cannot silently widen or narrow v1. The four numbers under
`legacyOracleLimits` are excluded from the production contract. Changing an executable legacy-
oracle value still requires updating
`limits.json`, this rationale, and both compatibility fixtures together; no implementation may treat
its presence as production authority.

## No maintenance policy

Resource rejection supplies backpressure; it does not authorize compaction or removal. None of these
limits starts a timer, cron, scheduler, checkpoint, revision, actor/replica retirement, visibility
fact expiry, or garbage collection. Applications split authored work into bounded atomic groups, and
the hosted adapter publishes only complete bounded application bundles. The existing explicit
maintenance policy remains unchanged.
