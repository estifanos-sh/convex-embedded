---
title: value
description: The binary codec, the Convex value, the one hash, and the generated limits every crate shares.
---

`crates/value` is the foundation every other crate stands on. It holds the binary codec every
generated call is written with, the Convex `Value` every document, argument and result crosses a
boundary as, the system's one hash, the host's reading of time, the device's entropy, and the
regions the core's memory is lent from. Its only dependencies are `sha2`, `serde_json`,
`zeroize`, and `libc` on Unix for mapping regions.

## The idea

Everything the system stores, sends, compares or hashes is a Convex value, so the codec decides
three things at once: how big each crossing is, whether two copies of a value are the same, and
whether a digest computed on the device matches one computed on the deployment. The crate's answer
is a **canonical encoding**: a value has exactly one byte form (minimal varints, object keys in
ascending order, no trailing bytes), and the reader refuses every other. With one form, equality
of values is equality of bytes, and a hash of the bytes is a hash of the value, so the hasher can
run while encoding instead of after. Convex's own value model (its types, its document size rule,
its 1,024-field bound) is the specification; the encoding is ours.

Hashing is **domain-separated**: every digest names a registered domain, framed with its parts'
lengths, so a digest of one kind can never be confused with another's. The domains are declared
once and generated into Rust and TypeScript, which must reproduce the same fixtures.

## Where it sits

- **Depends on:** nothing in the workspace.
- **Used by:** every other product crate but `pack` and `icu`, the bench crates and
  `tools/derive`. Its TypeScript counterpart is
  `packages/embedded/src/lib` (`Writer`, `Reader`, `Hasher`, the generated `LIMITS` and `Domain`).

## Main types

| Type                        | Role                                                                                                              |
| --------------------------- | ----------------------------------------------------------------------------------------------------------------- |
| `Value`                     | Null, Int64, Float64, Boolean, String, Bytes, Array, Object, and `CommitTs` (a placeholder resolved at commit)    |
| `Writer`                    | the encoder; also a measuring mode (counts bytes) and a hashing mode (feeds SHA-256 directly)                     |
| `Reader`                    | the strict decoder: minimal varints, tags in range, UTF-8, ascending keys, no trailing bytes                      |
| `Refusal`, `Fault`          | what a decode refused and where: truncated, non-canonical, overflow, trailing, malformed                          |
| `Lax`                       | a varint reader without the minimality check, for bytes a tag already proved (`lsm`'s blocks, runs and batches)   |
| `Encoded`, `Entries`        | a value kept as its validated bytes, and an iterator over an encoded object's fields                              |
| `Object`                    | sorted fields; lookup is a binary search                                                                          |
| `Minted`                    | a device id, `<table>\|<36 hex>` (16 bytes, then a 2-byte check), encoded as the table and the 16 bytes           |
| `Hosted`, `RowId`           | a deployment-minted id (base32 of a table number, 16 bytes and a checksum), and an id decoded as one or the other |
| `Tag`                       | the byte each variant is encoded behind, and the one NaN a float may hold                                         |
| `Shared`                    | a value's encoding as a range of a buffer a page's rows share, so taking rows up copies none                      |
| `Large`                     | Convex's refusal of a value past a document's bound, in Convex's words                                            |
| `Shape`, `Validator`        | a table's row encoding (presence bitmap, then values in name order); a compiled Convex validator                  |
| `Parts`, `Message`          | a reply built from the writer's bytes plus pieces moved in without copying                                        |
| `Hasher`, `Domain`, `Keyed` | domain-separated SHA-256 and HMAC-SHA256; `Hex`                                                                   |
| `Time`                      | a host's monotonic and wall readings, validated once                                                              |
| `Entropy`                   | draws from a keyed hash over a counter, seeded by the host's 32 bytes at open; v4 UUIDs                           |
| `Limits`, `Clocks`          | Convex's limits and the protocol's clock constants (generated)                                                    |
| `region`                    | the regions the core's memory is lent from: `Regions`, the global allocator a host installs, `Region`, `Turn`     |

## Generated files

`node tools/generate.ts` writes three files here: `limits.rs` (from
`packages/embedded/src/contract/limits.ts`), `domain.rs` (from `contract/digest.ts`), and
`digests.txt`, each domain's digest over fixed parts, which the generator checks Rust and
TypeScript both reproduce. Everything else is hand-written. See
[contracts and generated code](/architecture/contracts).

## Invariants

- **One representation.** A value has one canonical encoding, and the `Reader` refuses any other,
  so two equal values have equal bytes and a hash of the bytes is a hash of the value (the
  Principles' "a value keeps one representation").
- **One hash.** Every digest goes through `Hasher` under a registered domain; only the generated
  `domain.rs` can name one. Parts are framed with a big-endian length (`docs/spec/sync/contracts.yaml`,
  Hasher).
- **Limits are declared once.** Convex's limits and the protocol's bounds come from one
  declaration, generated into Rust and TypeScript (`docs/spec/sync/contracts.yaml`, Limits;
  `docs/spec/runtime/limits/fields.yaml`, `docs/spec/runtime/limits/documents.yaml`).
- **Time and entropy enter through the host.** Every core call takes one `Time`; the core reads no
  clock and draws no randomness of its own beyond an action's crypto (`docs/engineering/shape.yaml`, Time, Entropy).
- **`commitTs`.** A `CommitTs` placeholder is resolved in place to the commit's timestamp
  (`docs/spec/mutations/commit/timestamps.yaml`, Written).

## Where the cost lives

- Encode and decode are one pass over the value. `skip`, `span`, `measure` and `size` walk an
  encoding without building it or allocating; `size` is Convex's document size, computed without
  recursion.
- A hashing `Writer` hashes as it encodes, never building the bytes first.
- Decoding a list of like rows shares each field name (`Arc<str>`) across rows.
- `Reader` refuses a count larger than the bytes left before it reserves anything, so a hostile
  length costs nothing.
- `Object` inserts shift a vector, bounded by Convex's 1,024 fields.
- A region lends blocks from 64 KiB spans it maps itself, one size class a span, and hands a span
  back to the system once nothing in it is lent, so ending a turn or an engine returns its pages
  on every host (`docs/spec/storage/arenas.md`, Regions).

## Further reading

- [Data types](https://docs.convex.dev/database/types), Convex documentation: the value model this crate encodes.
- [Contracts and generated code](/architecture/contracts): how limits and domains are declared once.
- [Influences](/architecture/influences).
