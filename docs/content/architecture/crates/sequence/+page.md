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

## The idea

Two devices edit the same text offline; each inserts at "position 10". Positions are not stable
across replicas, so the engine never stores one. Every inserted item gets a unique id, and an
insert records the item it was typed after, its **left origin**. Placing an insert means finding
its origin and stepping past the items that belong between them, and two inserts into the same
gap are ordered by the sequence the deployment's log gave their records, so every replica that
applies the same records reaches the same order. Deletes leave the item in place, marked, so a
later insert can still find its origin (Conflicts, `docs/spec/fields/conflicts.yaml`, Tombstone).

Placement follows FugueMax, from Weidner and Kleppmann's "The Art of the Fugue": the scan from the
item after the left origin passes every item the record could not have known that stands in the
origin's subtree, and stops at the first item it knew or one outside that subtree, which keeps two
writers' concurrent runs from interleaving character by character (`v2/integrate.rs`). What we
changed: FugueMax names a left and a right origin and breaks ties between replicas by their ids;
here the deployment's log is the one sequencer, so a record names only its left origin (the item
its author saw after it is implied by the record's base), and a tie goes to the earlier sequence.

Merging by replay comes from Gentle and Kleppmann's Eg-walker: rather than keeping a merge
structure for all history, a version is merged by replaying the edits since a common version onto
the current state. Here that history is linear, since the deployment orders every record, so there
is no event graph to walk: a device folds its pending records onto the canonical version in counter
order, and a writer's branch replays from the lowest base its records reach (`v2/frame.rs`;
`docs/spec/storage/fields/cost.md`, Reopen). The engine was first built as Eg-walker's replay with FugueMax
placement and kept both ideas as the v2 engine replaced it.

That order is kept in a **counted B+ tree** of runs: each node knows how many items and visible
scalars lie beneath each child, so a position is one descent and an insert touches one path. The
visible text beside it is a **rope**, the same tree over chunks of text, so an edit splices a
chunk instead of copying the string. A third structure, the **view tree**, holds what renders in
pages whose boundaries are decided by the content (a key's hash decides where a page closes), so
the same value always has the same pages and the same digest, and an edit rewrites only the pages
it touched.

What decides a conflict is not this machinery but Convex. A collaborative field is written as a
plain value with `ctx.db.patch`; the engine computes the edits between the value the handler read
and the value it wrote, and the deployment replays the same mutation. If the deployment's run
produces the same edits, the record merges; if not, the deployment's run stands, as plain Convex
would have it, and the device keeps what it showed as a `rejected` revision (Merge,
`docs/spec/fields/merge.yaml`, Merged, Head).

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
| `Tree`                                   | a counted B+ tree of runs, with lazy tags and stubs: the order tree, the rope and the marks            |
| `v2::rope` (`Chunk`)                     | a text's visible scalars in chunks, beside its order; unread subtrees stay holes                       |
| `Marks`                                  | a rich text's mark view: stretches ordered by start, each item knowing how far its stretches reach     |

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
  placement never reads a later item's origins (`docs/spec/fields/conflicts.yaml`, Gap, Commutes).
- **Branches, placements, marks, keyed slots**: Conflicts (`docs/spec/fields/conflicts.yaml`).
- **The write law and model A**: Kinds and Merge (`docs/spec/fields/kinds.yaml`, `docs/spec/fields/merge.yaml`). A record past the
  protocol's command bound is refused `limitExceeded` and writes nothing.
- **Ids and widths**: Ids (`docs/spec/fields/ids.yaml`, Owner),
  Fields limits (`docs/spec/runtime/limits/fields.md`).
- **Claim**: Admission (`docs/spec/mutations/admission.yaml`, Claim).
- **Drops, purges, expiry and reclaim aliases**: `docs/spec/fields/drops.yaml`, `docs/spec/sync/reclaim.yaml`.

## Where the cost lives

- **Order tree:** a counted B+ tree, 32 children a node and 64 runs a leaf. A position is one
  descent; a range delete is a lazy tag on O(log n) nodes.
- **View tree:** content-defined pages; an edit re-chunks only the pages it touched, and digests
  are computed when a root is read.
- **Marks:** the mark view is an interval tree its pages persist. A keystroke stabs it once,
  descending only into items whose stretches reach the position, so it costs O(log M + stretches
  met) mark pages and reads no order page to rank a mark. At 20 and 200 keys a keystroke reads 8
  order pages both times (it read 128 and 1,208 when it searched every key).
- **Copy on write:** shared directories and chunks clone by reference count; a write copies a
  logarithmic path.
- **Persistence:** only nodes changed since the last write are written, once per batch, feed page
  or snapshot, with sibling leaves grouped up to 24 KiB.
- **Lazy open:** a field opens at its tops. A plain or rich text's order, view and mark view are
  read only where a walk or an edit's offsets step; the rope holds unread subtrees as holes and a
  slice fills only the leaves it reaches. A list's records past its kept overlay are placed in one
  walk from one copy (`Field::reach_each`). In the rich feed gate, 100k to 1M characters, a
  keystroke's allocations went from 117,259 → 882,775 (whole open) to 45,266 → 59,720 once marks,
  rope and checkpoints were lazy.
- **Checkpoints:** a logged step weighs its own bytes and the page bytes its replay reads, and the
  next checkpoint is written once the steps weigh what the last one wrote, so the log never grows
  with the whole value (`docs/spec/storage/fields/overlay.md`, Steps).
- **What grows:** tombstones until a drop or purge, each writer's overrides, and reclaim aliases.

## Further reading

- M. Weidner, M. Kleppmann, [The Art of the Fugue: Minimizing Interleaving in Collaborative Text Editing](https://arxiv.org/abs/2305.00583),
  IEEE Transactions on Parallel and Distributed Systems, 2025: FugueMax, the placement rule.
- J. Gentle, M. Kleppmann, [Collaborative Text Editing with Eg-walker: Better, Faster, Smaller](https://arxiv.org/abs/2409.14252),
  EuroSys 2025: merging by replay.
- D. Comer, [The Ubiquitous B-Tree](https://doi.org/10.1145/356770.356776), ACM Computing
  Surveys, 1979: the tree the order, rope and marks are built on.
- H.-J. Boehm, R. Atkinson, M. Plass, [Ropes: an Alternative to Strings](https://doi.org/10.1002/spe.4380251203),
  Software: Practice and Experience, 1995.
- [Collaborative fields](/features/collaborative-fields) for how an application uses them.
