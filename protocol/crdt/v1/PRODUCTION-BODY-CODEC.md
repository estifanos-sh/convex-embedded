# Production group body codec

Status: **normative version-one byte and admission contract, not a production implementation or
public API**. This document fixes the complete bytes exercised by the manifest-hashed body and
bundle fixtures. It extends the ratified 75-byte prelude and container addresses in
[`PRODUCTION-CODEC.md`](./PRODUCTION-CODEC.md). Independent TypeScript and Rust subjects execute the
same strict decoding, byte-derived workload meters, invalid precedence, and readable-semantic
equivalence. Production use remains gated on implementing this exact contract, fuzzing the actual
decoders, and proving the actual Convex adapter; those are implementation obligations and do not
leave an alternate byte grammar open. The readable `CCRD/v1` codec remains incompatible test data.

## Primitive framing

`vu32` is unsigned little-endian base-128 with a maximum of five bytes. The fifth byte may contain
only its low four bits. Multi-byte encodings whose final seven-bit payload is zero are noncanonical.
Every length and variable collection count below uses `vu32` and is checked against its workload
limit and the remaining frame before proportional allocation.

A string is `vu32 byteLength || UTF-8`. UTF-8 must be well formed; no Unicode normalization occurs.
The authoring boundary rejects unpaired UTF-16 surrogates before encoding rather than accepting the
replacement character emitted by `TextEncoder`.

Fixed identity references use the raw widths from [`IDENTITY.md`](./IDENTITY.md). Every referenced
actor must be nonzero. A nullable fixed identity is `00` for absent or `01 || identity` for present;
other markers are noncanonical. Booleans outside canonical values use exactly `00` and `01`.

The body begins immediately after the 75-byte prelude and carries exactly `operationCount`
operations. Causal dependency arrays never occur in production bytes: the prelude's fixed
`authorContextRoot[32]` commits the one engine-derived sparse author context. Operation ids are
derived from the prelude group id and zero-based operation ordinal and are never repeated in the
body. The final operation must end at `declaredBytes`; an absent field is `truncated` and any
remaining byte is `trailingBytes`.

## Canonical values

| Tag  | Type          | Payload                                                         |
| ---- | ------------- | --------------------------------------------------------------- |
| `00` | `null`        | none                                                            |
| `01` | `false`       | none                                                            |
| `02` | `true`        | none                                                            |
| `03` | `string`      | string                                                          |
| `04` | `bigint`      | signed magnitude                                                |
| `05` | `number`      | eight IEEE-754 binary64 bytes, big-endian                       |
| `06` | `ArrayBuffer` | `vu32 byteLength \|\| raw bytes`                                |
| `07` | container ref | creating `OperationIdV1[25]`; kind is derived from causal state |
| `08` | array         | `vu32 count \|\| value...`                                      |
| `09` | object        | `vu32 count \|\| (string key \|\| value)...`                    |

The bigint signed-magnitude descriptor is one byte. `00` is zero. `01..20` is a positive magnitude
of 1 through 32 bytes. `81..a0` is a negative magnitude of 1 through 32 bytes. Magnitudes are
big-endian and their first byte is nonzero. Negative zero, a redundant leading zero, a reserved
descriptor, or a magnitude over 256 bits is noncanonical. This bound applies to one authored value
or count delta. A materialized count remains an exact sum and is not narrowed to 256 bits.

Numbers preserve every finite value, subnormal, infinity, and the sign of zero. Every NaN is encoded
as `7ff8000000000000`; a decoder rejects every other NaN bit pattern. Therefore `0` and `-0` are
distinct canonical values, while all JavaScript NaNs are one canonical value. A `bigint` and a
`number` remain distinct even when numerically equal.

Object entries are strictly increasing by key UTF-8 bytes and unique. Empty and multilingual keys
are valid, no normalization occurs, and prototype-sensitive strings such as `__proto__` are data.
The binding snapshots only acyclic plain objects, dense arrays, and copied `ArrayBuffer` values at
the operation call. It rejects accessors, custom prototypes, symbol keys, sparse arrays, typed
arrays, detached buffers, `undefined`, and cycles. A decoder must construct prototype-sensitive keys
without invoking prototype setters.

One encoded value, from its tag through its last descendant, is metered independently as
`encodedValueBytesPerValue`. `decodedByteStringBytesPerLeaf` is a different meter: it bounds the raw
decoded bytes of one `ArrayBuffer` leaf in the readable test codec. Neither name substitutes for the
other.

## Operation bodies

Container addresses are cursor fields, not separately framed byte strings. Root consumes its one
`00` byte and the next byte belongs to the following field. Dynamic consumes `01` plus its 25-byte
creator id.

| Tag  | Operation               | Payload after tag                                                 |
| ---- | ----------------------- | ----------------------------------------------------------------- |
| `00` | `containerCreate`       | container-kind byte                                               |
| `01` | `registerAssign`        | address, value                                                    |
| `02` | `countAdd`              | address, signed magnitude                                         |
| `03` | `setAdd`                | address, value                                                    |
| `04` | `setRetract`            | address, value                                                    |
| `05` | `mapAssign`             | address, string key, value                                        |
| `06` | `mapRetract`            | address, string key                                               |
| `07` | `sequenceInsert`        | address, nullable `PositionIdV1`, value                           |
| `08` | `sequenceMove`          | address, `ElementIdV1`, nullable `PositionIdV1`                   |
| `09` | `sequenceRetract`       | address, `ElementIdV1`                                            |
| `0a` | `textInsert`            | address, nullable `ScalarIdV1`, nonempty string                   |
| `0b` | `textRetract`           | address, scalar-id list                                           |
| `0c` | `textMarkAssign`        | address, scalar-id list, string key, value, affinity byte         |
| `0d` | `textMarkRetract`       | address, scalar-id list, string key, affinity byte                |
| `0e` | `treeInsert`            | address, nullable `NodeIdV1`, nullable `PositionIdV1`, value      |
| `0f` | `treeMove`              | address, `NodeIdV1`, nullable `NodeIdV1`, nullable `PositionIdV1` |
| `10` | `treeRetract`           | address, `NodeIdV1`                                               |
| `11` | `groupVisibilityAssign` | target `GroupIdV1`, visible byte                                  |

Container-kind tags remain `00 register`, `01 count`, `02 set`, `03 map`, `04 sequence`, `05 text`,
and `06 tree`. A scalar-id list is `vu32 count` followed by strictly increasing unique
`ScalarIdV1[27]` entries. Public callers may supply scalar ids in any order; the binding snapshots,
sorts, and rejects duplicates before encoding. Both text-mark operations require a nonzero count;
an empty mark range is noncanonical and is rejected before the key, value, or affinity is decoded.

The required mark affinity byte packs `(start, end)` as `00 = fixed/fixed`,
`01 = fixed/expand`, `02 = expand/fixed`, and `03 = expand/expand`. No omitted
or sentinel form exists; every other byte is an unknown tag.

`containerCreate` carries no owner operation or owner path. Its id is its derived operation id. The
engine derives ownership from exactly one same-group occurrence of the created ref in a
value-bearing contribution and records the resulting canonical value path. A ref used as the
selector of `setRetract` is validated but is not an owner publication. Zero publications reject the
terminal `invalidGroup` disposition with bounded cause `ownerMissing`; multiple publications reject
that same disposition with bounded cause `ownerNotUnique`. Neither cause expands the closed hosted
group-code union. Production has no caller-supplied owner operation or path, so the readable
fixture's `ownerInvalid` and `ownerPathMismatch` remain structural tests of that explicit test-only
shape and are not production outcomes. A forged/wrong-scope ref or ownership cycle likewise rejects
the whole group semantically. The readable codec's explicit owner fields must never be copied into
production, and a missing publication must never be repaired with a synthetic self-owner.

## Deterministic workload meters

These are the codec-one admission maxima. A production adapter must enforce them from the decoded
bytes, and a later measurement that shows one is unsuitable requires a new registered contract; it
must not silently substitute another number or a caller-supplied metric.

| Meter                                            |         Maximum |
| ------------------------------------------------ | --------------: |
| Raw complete group                               |         256 KiB |
| Encoded recursive value                          |         192 KiB |
| Authored bigint magnitude                        |        32 bytes |
| Distinct touched/referenced containers per group |              64 |
| Value nesting                                    |              16 |
| Array items                                      |           8,192 |
| Object entries                                   |           1,024 |
| Canonical value nodes per group                  |           8,193 |
| Text referenced ids per operation/group          |   4,096 / 8,192 |
| Raw CRDT group bytes per push                    |           1 MiB |
| Groups / operations per push                     |     256 / 1,024 |
| Distinct fields / containers per push            |         64 / 64 |
| Value nodes / referenced ids per push            | 32,768 / 16,384 |
| Text scalars per push                            |         131,072 |
| Merge work units per push                        |          65,536 |

Touched containers include operation targets, newly created containers, and every distinct
container ref nested in a canonical value. The aggregate meter key includes the adapter-derived raw
`FieldLineageKeyV1[32]` and decoded epoch; equal `ContainerIdV1` bytes in two member scopes are not collapsed. This
does not redefine durable identity, which remains field-lineage scoped across epochs under
[`IDENTITY.md`](./IDENTITY.md). A work unit is one author-context known-root lookup per group, one operation visit, explicit
reference visit, canonical value-node visit, owner-publication occurrence, tree-placement
inspection, text-scalar creation, or implicit-retraction contribution inspection. The hosted
adapter must meter the complete application bundle; a per-group maximum may not multiply without
an aggregate check.

The workload corpus carries actual complete `CGRP/v1` bytes for every member together with the
authorized final or provisional field-lineage tuple. Both independent readers derive
`FieldLineageKeyV1` exactly as
`SHA256(UTF8("convex-crdt/field-lineage-key/v1\0") || kind:u8 || bodyLength:u32_be || body)`,
where final body is the three `u32_be`-length-prefixed UTF-8 values `(table, hostedRowId, field)` and
provisional body is the raw 32-byte `pf1_` digest. They then form `CausalScopeV1` as
`lineageKey[32] || epoch:u64_be`. Production receives the tuple only from its authorized field
registry and never accepts a caller-supplied lineage key. The batch readers derive every push meter
by decoding the preludes, fixed author-context roots, operations, scalar lists, text, and recursively
nested canonical values; no case supplies its measured workload as input. Boundary cases that reach
a later ceiling say so explicitly. The obsolete row-per-operation planning proxy counted one group
row, one operation row, one inserted-text scalar row, and one explicit referenced-id row. It remains
only as historical workload evidence in older fixtures; it is not an admission meter or accepted
Convex storage layout. The component-native immutable-page contract and its measured read/write
sets replace that proxy.

## Canonical CRDT bundle frame

The CRDT portion of one application mutation is one exact `CBND/v1` byte string. An ordinary-only
mutation carries no `CBND/v1` value; an encoded frame is therefore never empty. The frame is not the
whole application mutation: ordinary arguments, reads, revisions, schedules, uploads, results, and
after-images retain their native Convex encodings. The outer replay fingerprint commits those native
values together with the exact `CBND/v1` bytes. This keeps the custom codec limited to the data both
the Rust client and TypeScript hosted kernel must interpret identically.

```text
offset  width  field
0       4      literal ASCII `CBND` (`43 42 4e 44`)
4       1      version `01`
5       4      declaredBytes:u32_be
9       2      memberCount:u16_be
11      ...    members in official application order
```

`memberCount` is `1..256`. Each member is:

```text
fieldLineage || groupBytesLength:u32_be || complete CGRP/v1 bytes
```

`fieldLineage` is the explicit sum below. Lengths are UTF-8 byte lengths, use the same minimal
`vu32` as group bodies, and are checked against both the remaining frame and their limit before
allocation or decoding.

```text
00 || table || hostedRowId || field
01 || provisionalDigest[32]
```

For final lineage, `table` and `hostedRowId` are each at most 128 bytes and `field` is at most 1,024
bytes. The provisional payload is the raw digest behind the exact retained `pf1_` spelling, never
the string spelling. Other tags are invalid. The decoder derives `FieldLineageKeyV1` from this
structured value and derives `CausalScopeV1 = key[32] || epoch:u64_be` from the enclosed group; the wire
never carries either derived key. At the handler-authorized `ctx.db.doc.apply`, the component must
compare the next framed lineage with the field capability supplied by application code. The staging
frame routes a claim; it does not grant field authority.

`groupBytesLength` must equal the enclosed `CGRP/v1.declaredBytes`, and the complete group decoder
must exhaust that slice. Each complete group is limited to 262,144 bytes. After existing hosted
settlement/owner/fingerprint classification, an unseen 262,145-byte claim rejects as
`group:limitExceeded` at this codec boundary, mapping to the outer `limitExceeded` result before
operation/value allocation or durable identity admission. It creates no group settlement or feed
member. This does not narrow the structural `u32` prelude domain. Raw group bytes sum across members and are limited to 1 MiB. Operations sum
to 1,024, distinct derived lineage keys to 64, and every other bundle meter in this document is
derived while walking the same bytes. The maximum representable valid frame under these limits is
1,379,083 bytes: 11 header bytes, 1,048,576 group bytes, and 256 maximum-width final-lineage/member
frames. `declaredBytes` above that value is rejected before member allocation. This replaces the
former unratified-envelope remainder; exact frame bytes, rather than a caller metric, determine
Convex argument overhead.

Frame order is the official CRDT member order. It is not sorted by field or identity, and batching,
retry, or receipt pagination may not reorder it. Reusing one `(FieldLineageKeyV1, GroupIdV1)` inside
the frame is rejected context-free: byte-identical reuse is `duplicateMember`; different complete
group bytes are `identityConflict`. The same raw group id under a different lineage key is a
different durable identity. No dependency array, caller-supplied scope, metric, fingerprint, actor,
epoch, or operation count occurs outside the complete group bytes.

The versioned CRDT-bundle fingerprint is
`SHA256(UTF8("convex-crdt/bundle-fingerprint/v1\0") || declaredBytes:u32_be || completeFrame)`.
It is a sub-fingerprint used by the outer replay fingerprint, never an idempotency identity by
itself. Strict fixtures cover multilingual final lineage, raw provisional lineage, mixed scopes,
duplicate classification, count/length precedence, malformed UTF-8, exact meter boundaries, and
trailing bytes through independent TypeScript and Rust decoders.

Convex function-argument bytes and transaction `bytesWritten` are independent meters. The workload
fixture records their arithmetic separately. `CBND/v1` now fixes the exact custom-CRDT sub-frame
overhead and its 1,379,083-byte maximum; native Convex values outside that sub-frame and actual
deployment argument accounting remain production-adapter measurements rather than invented
constants.

Raw group and encoded-value bytes are exact canonical slices. Decoded authored content is a separate
current-oracle proxy and is not evidence that an encoded maximum is reachable after framing. Planned
normalized rows and bytes are computed from the complete speculative CRDT plan before any durable
write. Crossing any accepted deterministic meter rejects atomically as `limitExceeded`.

## Rejection and allocation order

The ratified prelude precedence remains unchanged. Once the complete prelude establishes an identity,
the hosted identity-before-epoch rules run before body semantics. For an unseen identity, the raw
group workload ceiling is checked before operation allocation. The complete fixed author-context
root is read in prelude order, then the minimum one tag per declared operation is checked against the
remaining frame before allocating the operation collection. Known-root admission is semantic and
occurs only after the complete production identity and scope exist; the decoder never interprets the
32 digest bytes as caller-selected dependency ids.

Within one value or operation, tag and fixed fields are established in wire order. A declared
length/count is checked for canonical `vu32`, its applicable workload maximum, and remaining bytes
before allocation. `limitExceeded` therefore precedes a later malformed payload when the declared
meter is already excessive. Otherwise an earlier unknown tag, invalid marker, noncanonical integer,
invalid UTF-8, zero actor, or scalar offset overflow wins at the field where it is established.

Fixture error categories are diagnostic test data. After a production identity exists, deterministic
meter failures map to `limitExceeded`; other exact body failures map to durable `invalidGroup` with
the fixture category only in the bounded nonpersisted cause. This document does not change the
closed hosted rejection union.

## Acceptance gate

The body and bundle corpora are `production-codec/value.json`, `operation.json`,
`workload.json`, and `bundle.json`.
Independent TypeScript and Rust test subjects must consume their exact bytes, reject their exact
invalid precedence cases without proportional allocation, and execute compatible decoded ordinary
groups through the existing readable reference semantics. Node, built-package Chromium, and Rust
must agree. Fuzzing must prove arbitrary bytes cannot panic or allocate beyond a declared accepted
meter.

These independently reviewed subjects remain test-only. Passing them does not authorize a `src`
production codec, a merge engine, a package/crate runtime export, hosted settlement, or a Convex
adapter. Those production implementations, fuzzing, and real Convex resource evidence must prove
this ratified contract before the package exports it.
