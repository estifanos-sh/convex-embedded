---
title: sequence
description: The merge engine for collaborative fields, its write law, ids and wire forms, shared by the device and the deployment.
---

`crates/sequence` is the engine behind collaborative fields, apart from any store. It holds the
v2 engine (one persistent state per field: an order tree and a view tree per container, placement
from the left origin, branches, and every collaborative kind), the write law that turns a plain
value written with `ctx.db.patch` into edits (`diff`), ids and keys, the wire forms of records,
the digest grammar, and a record's claim. Pages are read and written through a port, `v2::Nodes`,
which the device's store and the deployment's component each implement.

`packages/embedded/src/sequence` is the same engine in TypeScript, for the deployment. The merge
race (`node packages/embedded/bench/run.ts --race merge`) holds the two ports to one output; a
change to one is a change to both.

## Where it sits

- **Depends on:** `value`, `rustc-hash`.
- **Used by:** `storage` (the device's field store), `remote` (records, writers, kinds), `bench`.

## Main types

| Type                                     | Role                                                                                                   |
| ---------------------------------------- | ------------------------------------------------------------------------------------------------------ |
| `v2::Field`                              | one field's state: `open`, `lazy`, `place`, `resolve`, `apply`, `persist`, `root`, `value`, collection |
| `v2::Nodes`                              | the page port: `read`, `write`, `retire`, and optional lookup hints                                    |
| `Integrate`                              | placement of a record's inserts from their left origins                                                |
| `Order`, `View`                          | the two trees: the canonical order of items, and the visible value in content-defined pages            |
| `Frame`, `Held`                          | a writer's branch: the shared order plus that writer's overrides                                       |
| `Text`, `List`, `Map`, `Set`, `MarkEdit` | the kinds                                                                                              |
| `Diff`, `Base`                           | the write law: the edits between the base a write was made on and the value written                    |
| `Id`, `Writer`, `Key`                    | 25-byte ids, 17-byte writers, Convex's index sort key                                                  |
| `Record`, `Edit`, `Change`               | the wire forms                                                                                         |
| `Fits`, `Logged`                         | Convex's bounds, checked before work grows with a value                                                |
| `Claim`, `Digest`                        | a record's claim and the visible digest grammar                                                        |
| `Tree`                                   | a counted B+ tree of runs, with lazy tags and stubs                                                    |

## How a write becomes a merge

A collaborative field is written as a plain value. The device's store computes, with `Diff`, the
edits between the base `B` the handler read and the value it wrote, and records them. On the
deployment the sequencer compiles the same write against `B` with the TypeScript port: if the
deployment's edits equal the record's byte for byte, the record merges (model A) and its edits
become canonical as authored. Otherwise the record Heads: the deployment run's writes stand, as
plain Convex would have them, placed as a Head entry on the writer's branch, and the device
archives the version it showed as a `rejected` revision. Placement
then integrates each insert from its left origin, ordering two writes into one gap by the log's
sequence, so every replica converges on one order.

## Adapting pages

| Store        | Implementation                                                  | Pages live in                                       |
| ------------ | --------------------------------------------------------------- | --------------------------------------------------- |
| Device       | `Paged` in `crates/storage/src/fields/paged.rs`                 | the store's field-order and field-view keyspaces    |
| Deployment   | `Store` in `packages/embedded/src/component/sequenced/store.ts` | the component's `orderPages` and `viewPages` tables |
| Small fields | `Inline` (`v2/inline.rs`)                                       | the container's directory entry                     |
| Memory       | `Memory`                                                        | a map, for measurement and tests of the engine      |

A deployment page not yet fetched raises a miss; the caller fetches it and runs again.

## Invariants

- **Positions**: placement from the left origin; two writes into one gap ordered by sequence;
  placement never reads a later item's origins (Conflicts, "Positions").
- **Branches, placements, marks, keyed slots**: Conflicts (`docs/laws/conflicts.md`).
- **The write law and model A**: Fields (`docs/laws/fields.md`, "Merge", "Head"). A record past the
  protocol's command bound is refused `limitExceeded` and writes nothing.
- **Ids and widths**: Identity and lifecycle ("Owner", "Widths", "Bounds").
- **Claim**: Admission (`docs/laws/admission.md`, "Claim").
- **Drops, purges, expiry and reclaim aliases**: Retention and recovery (`docs/laws/retention.md`).

## Where the cost lives

- **Order tree:** a counted B+ tree, 32 children a node and 64 runs a leaf. A position is one
  descent; a range delete is a lazy tag on O(log n) nodes.
- **View tree:** content-defined pages; an edit re-chunks only the pages it touched, and digests
  are computed when a root is read. Marks change O(height) pages per interval.
- **Copy on write:** shared directories and chunks clone by reference count; a write copies a
  logarithmic path.
- **Persistence:** only nodes changed since the last write are written, once per batch, feed page
  or snapshot, with sibling leaves grouped up to 24 KiB.
- **Lazy open:** pages are read only when a walk reaches them.
- **What grows:** tombstones until a drop or purge, each writer's overrides, and reclaim aliases.
