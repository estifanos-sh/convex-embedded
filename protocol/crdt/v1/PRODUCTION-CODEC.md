# Production group codec

This document and [`PRODUCTION-BODY-CODEC.md`](./PRODUCTION-BODY-CODEC.md) are the normative
version-one byte contract for durable custom-CRDT groups and the exact `CBND/v1` CRDT sub-bundle
frame. The manifest-hashed fixtures and independent TypeScript and Rust subjects ratify the grammar,
canonical encodings, limits, and invalid precedence. They do not constitute a production encoder,
decoder, merge engine, or Convex adapter. The readable [`CCRD/v1`](./CODEC.md) format remains
test-only and is not a compatible encoding.

## Group discriminator and prelude

Version 1 production groups use the durable discriminator `CGRP/v1`. Every complete group begins
with this exact 75-byte prelude:

```text
offset  width  field
0       4      literal ASCII `CGRP` (`43 47 52 50`)
4       1      version `01`
5       4      declaredBytes:u32_be
9       24     GroupIdV1 raw bytes
33      8      epoch:u64_be
41      32     authorContextRoot[32]
73      2      operationCount:u16_be
```

`declaredBytes` is the byte length of the complete group, including this prelude. It must equal the
enclosing frame length supplied to the prelude reader. Both lengths are unsigned 32-bit values. A
complete group is at least 75 bytes. This structural prelude ratifies no smaller workload ceiling;
in particular, 262,145 is structurally admissible to the prelude reader. Complete codec-one
admission separately caps a framed group at 262,144 bytes and rejects the next byte as
`limitExceeded` before proportional body allocation. The structural `u32` domain remains necessary
to read the identity bytes and preserve existing-settlement/owner/fingerprint precedence without
admitting or publishing an unseen oversized identity or pretending that Convex may spend that work.

The shared prelude fixtures carry the exact 75-byte prefix separately from `enclosingFrameBytes`.
This lets the vectors review the fixed header and maximum declared length independently from the
body. A fixture status of `valid` means only that the prelude is valid for the supplied enclosing
length. It never claims that the 75 bytes alone form a valid complete group; the complete decoder
specified in `PRODUCTION-BODY-CODEC.md` must still consume and validate the body required by its
counts.

`GroupIdV1` is the fixed identity from [`IDENTITY.md`](./IDENTITY.md): a nonzero 16-byte actor followed
by an unsigned 64-bit big-endian counter. `epoch` is unsigned 64-bit big-endian and is canonical group
content, not part of the group id. `authorContextRoot` is the raw 32-byte digest of the one
`CausalContextRootV1` the local engine derived at the author cut. It is not a dependency list, a
client-selected frontier, or sufficient evidence by itself: hosted admission accepts it only when
that exact lineage-and-epoch-bound root is already registered or was derived by an earlier member of
the same bounded atomic bundle. The all-zero digest is structurally well formed but will ordinarily
fail that later known-root admission. `operationCount` is the one hard cardinality bound in the
prelude: `1..256`. Zero is the existing `emptyGroup` failure and 257 or greater is `limitExceeded`.

The prelude order is significant. First-failure precedence follows field establishment: magic is
established and validated before version, then `declaredBytes`, the complete group id and its actor,
`epoch`, the complete `authorContextRoot`, and `operationCount` must each be present in wire order.
Once every fixed field is present, both lengths are checked for the 75-byte minimum and then for equality before the
operation count bound. Thus bad magic wins over a bad version, a bad version
wins even when the rest of the prelude is truncated, zero actor wins over a declared-length
mismatch, and a declared-length mismatch wins over an empty or excessive operation count. The shared combined-invalid
fixtures make this precedence normative.

The earlier 44-byte fixture-only draft put `dependencyCount:u8` at offset 41 and a dependency array
before the operation bodies. No production encoder, durable store, or public API ever emitted that
draft. Version byte `01` is therefore corrected in place before implementation; accepting the old
shape would violate `law:crdt-sparse-causal-context`. If old-shaped bytes are ever found outside this
test corpus, they are unsupported test artifacts rather than another accepted `CGRP/v1` encoding.

Invalid magic or an unsupported version cannot establish a production identity. Once the complete
fixed group id is present and its actor is nonzero, the identity is available for the identity-before-
epoch and bounded-length classification specified by `IDENTITY.md`. The complete body contract
ratifies the later body-error-to-settlement mapping.

## Container addresses

Every operation-body position that addresses a container will use one of these canonical encodings:

```text
00
01 || OperationIdV1[25]
```

Every CRDT field has exactly one root container whose kind is fixed by that field's schema. Tag `00`
addresses that root and is the complete address; it carries no name, length, or kind. A suffix after
`00` is `trailingBytes`. Multiple structures within one field compose through dynamic containers
owned by operations. Atomic work spanning multiple fields is composed by the replay bundle rather
than by introducing another root address.

Tag `01` addresses a dynamic container by the raw 25-byte `OperationIdV1` that created it. The first
16 bytes of that operation id are a nonzero actor id. The address carries no container kind; kind is
validated from causal state and the addressed operation rather than duplicated in the wire address.
Every other tag is unsupported in v1.

Address first-failure precedence rejects a suffix after the complete root address. For a dynamic
address, the complete operation id and its nonzero actor are checked before trailing bytes, so
`zeroActor` wins over `trailingBytes`. An unknown tag is rejected immediately.

## Ratified fixture categories

The shared prelude and container-address vectors use these exact structural categories:

- `invalidMagic`, `unsupportedVersion`, and `truncated` for framing that cannot be read;
- `declaredLengthMismatch` when `declaredBytes` differs from the enclosing frame length;
- `zeroActor` for a fixed identity whose actor bytes are all zero;
- `emptyGroup` for `operationCount == 0`;
- `limitExceeded` when the hard operation-count maximum is exceeded;
- `unknownTag` and `trailingBytes` for the corresponding container-address failures.

These categories describe the fixture boundary only. The durable hosted mapping of an established
identity to `invalidGroup`, `limitExceeded`, or another group settlement remains part of the replay-
bundle admission gate.

## Implementation boundary

The companion body contract specifies operation field order, canonical values, bundle framing,
known-root admission ordering, and byte-derived workload limits. What remains is implementation and
integration evidence: production package/crate exports, hardened streaming decoders, the Rust client
kernel, the TypeScript hosted kernel, and the actual Convex adapter. None may copy the readable
`CCRD/v1` body, reinterpret the prelude fixture as a complete group, or introduce a second grammar.
