# Canonical group bytes (test contract)

This document defines the byte identity used by the v1 conformance suite. It is
a test-only contract for comparing independent TypeScript and Rust engines. It
does not add a production codec, a package export, or a durable on-disk format.
An implementation may use another internal representation, but a conformance
subject receives these bytes and must decode them without consulting fixture
JSON.

All integers used for framing are unsigned 32-bit values encoded as minimal
little-endian base-128 varints. A varint is at most five bytes; its fifth byte
may contain only the low four bits. A multi-byte varint whose final seven-bit
payload is zero is noncanonical. Lengths and collection counts therefore fit
in `u32`. Product resource limits are intentionally separate from this
structural maximum and remain an implementation-gate decision.

A string is a byte-length varint followed by well-formed UTF-8. No Unicode
normalization is performed. Strings containing invalid UTF-8 are rejected.
Lists called “sorted” below are strictly increasing by unsigned lexicographic
comparison of their UTF-8 bytes and contain no duplicates.

## Envelope and derived identities

Every group is encoded in this order:

1. four literal magic bytes `43 43 52 44` (`CCRD`);
2. version byte `01`;
3. actor-id string;
4. canonical unsigned-decimal counter string;
5. canonical unsigned-decimal epoch string;
6. sorted dependency group-id list: count, then strings;
7. operation count, then operations in authored order.

The actor must be nonempty and must not contain `:`. A canonical unsigned
decimal is `0` or a nonzero digit followed by digits. Counters and epochs
are decimal strings so their domain is not reduced to JavaScript's safe-number
range.

The group id is omitted and derived as `<actor>:<counter>`. Operation ids are
omitted and derived as `<actor>:<counter>:<zero-based ordinal>`. A sequence
insert's element id and a tree insert's node id equal their derived operation id
and are also omitted. Encoders reject an input whose explicit identities do not
match those derivations.

Nullable identities use one marker byte: `00` for null; `01` followed by the
string for present. Any other marker is noncanonical. Booleans outside value
encoding use `00` and `01`.

## Containers, values, and paths

Container kinds use one byte:

|  Tag | Kind       |
| ---: | ---------- |
| `00` | `register` |
| `01` | `count`    |
| `02` | `set`      |
| `03` | `map`      |
| `04` | `sequence` |
| `05` | `text`     |
| `06` | `tree`     |

Canonical values use one tag byte followed by the listed payload:

|  Tag | Value     | Payload                                                                    |
| ---: | --------- | -------------------------------------------------------------------------- |
| `00` | null      | none                                                                       |
| `01` | false     | none                                                                       |
| `02` | true      | none                                                                       |
| `03` | string    | string                                                                     |
| `04` | integer   | canonical signed-decimal string                                            |
| `05` | float     | exactly eight bytes, the hexadecimal fixture bits in big-endian byte order |
| `06` | bytes     | byte-length varint and raw bytes                                           |
| `07` | container | operation-id string and container-kind byte                                |
| `08` | array     | count and recursively encoded values                                       |
| `09` | object    | count and entries, each a key string then value                            |

A canonical signed decimal is `0`, a nonzero positive decimal, or `-` followed
by a nonzero decimal. Float bits preserve every IEEE-754 binary64 bit pattern,
including signed zero and infinities; all NaNs collapse to
`7ff8000000000000`. Object entries are strictly sorted by key UTF-8 bytes.
Bytes in JSON fixtures use canonical padded base64, but the byte encoding holds
only the decoded raw bytes.

A value path is a count followed by segments. A key segment is tag `00` then a
string. An array-index segment is tag `01` then a canonical unsigned-decimal
string.

## Operations

Each operation begins with its one-byte tag. Fields then appear in this exact
order. `scalarIds` is a sorted string list. `afterScalarId`, `parentNodeId`, and
`afterPositionId` are nullable strings.

|  Tag | Type                    | Payload after tag                                                      |
| ---: | ----------------------- | ---------------------------------------------------------------------- |
| `00` | `containerCreate`       | kind, owner operation-id string, owner path                            |
| `01` | `registerAssign`        | container-id string, value                                             |
| `02` | `countAdd`              | container-id string, signed-decimal delta string                       |
| `03` | `setAdd`                | container-id string, value                                             |
| `04` | `setRetract`            | container-id string, value                                             |
| `05` | `mapAssign`             | container-id string, key string, value                                 |
| `06` | `mapRetract`            | container-id string, key string                                        |
| `07` | `sequenceInsert`        | container-id string, after-position-id, value                          |
| `08` | `sequenceMove`          | container-id string, element-id string, after-position-id              |
| `09` | `sequenceRetract`       | container-id string, element-id string                                 |
| `0a` | `textInsert`            | container-id string, after-scalar-id, nonempty text string             |
| `0b` | `textRetract`           | container-id string, scalar-id strings                                 |
| `0c` | `textMarkAssign`        | container-id string, scalar-id strings, key string, value              |
| `0d` | `textMarkRetract`       | container-id string, scalar-id strings, key string                     |
| `0e` | `treeInsert`            | container-id string, parent-node-id, after-position-id, value          |
| `0f` | `treeMove`              | container-id string, node-id string, parent-node-id, after-position-id |
| `10` | `treeRetract`           | container-id string, node-id string                                    |
| `11` | `groupVisibilityAssign` | group-id string, visible byte                                          |

An operation id has the canonical form `<actor>:<counter>:<ordinal>`. A scalar
id appends `/<Unicode-scalar-offset>`. Identity strings are syntax checked by
the codec; semantic checks such as causality, ownership, valid scalar offsets,
and `group.actor-scoped-visibility` remain group validation.

## Acceptance and identity

The decoder consumes exactly one complete group. Invalid magic, an unsupported
version, truncation, trailing bytes, invalid UTF-8, unknown tags, nonminimal
varints, unsorted lists or objects, duplicate entries, invalid identity syntax,
noncanonical decimals/base64-derived values, and noncanonical NaNs are rejected
before delivery changes durable state.

The exact accepted byte sequence is the group's canonical identity. A repeated
group id with byte-identical accepted bytes is a duplicate of its prior
settlement. The same group id with different accepted canonical bytes is
`identityConflict`. Malformed or noncanonical bytes have no group identity and
must not create an applied, pending, or rejected group settlement.

The shared valid vectors pin every tag and field order. The shared invalid
vectors pin the codec error categories. [`limits.json`](./limits.json) proposes
smaller v1 bounds for nesting, values, groups, and hosted batches. The test
TypeScript and Rust group decoders enforce the registered raw-group, declared
collection, and decoded-group bounds; push-wide bounds remain unmodeled. These
are conformance implementations, not production codecs. Production remains
blocked until the proposed values are reviewed and the production framing and
decoders enforce every ratified bound before proportional allocation.
