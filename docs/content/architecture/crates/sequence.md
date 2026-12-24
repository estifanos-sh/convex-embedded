---
title: sequence
description: The merge engine for collaborative fields, its write law, ids and wire forms, shared by the device and the deployment.
---

`crates/sequence` is the engine behind collaborative fields, apart from any store. It holds two
engines, each for the kinds the product runs on it, and what both share:

- the **chunk core** (`chunk`): text, rich text, set, count, lists and trees whose items are plain
  values or objects whose declared keys are texts, rich texts, counts, sets, cells and maps of the
  last three, and maps whose fields are
  cells, values or such kinds (`docs/spec/fields/merge.yaml`, Holds). A container is a router
  of chunks, each an incarnation's live chars (or items, or keyed entries) in key order with
  their marks, kept by a fold that applies records' ops in commit order and
  re-keys a chunk past its bound. The device holds it through `storage::held`, the deployment
  through `component/chunked`.
- the **order-free fold** (`fold`): every other field, such as a list or tree whose items nest a
  list or tree. A field is the rows its writers logged; the fold of a set of rows is one
  value in every causal order they arrive in (`docs/spec/fields/merge.yaml`, Fold), and a view at a frontier is
  that fold filtered to the rows the frontier names. The device keeps it in its field log
  (`storage::fields`), the deployment in `component/sequenced`.
- the **write law** (`diff`): the edits a plain value written with `ctx.db.patch` authors against
  the base it was written on, for every kind, so the device's record and the deployment's compile
  compare as bytes (`docs/spec/fields/kinds.yaml`, Diff).
- ids, writers and Convex's index sort key, Convex's bounds (`Fits`), and the codec the fold's
  rows spell their ids in (`codec`).

The component runs the order-free fold and the chunk core's correction, record and finish as
WebAssembly, built by `node tools/build.ts sequence` (`component.rs`). A chunk core call keeps
nothing for the next: it takes the documents it may read and answers those it moved.
`packages/embedded/src/sequence` is what the deployment still runs in TypeScript: the chunk core's
render and document codecs, and the field log's rows.

## The idea

Two devices edit the same text offline; each inserts at "position 10". Positions are not stable
across replicas, so neither engine stores one. The chunk core gives every char a key that sorts
between the two neighbours its author saw (`chunk::mint`: a run and an offset, after LogootSplit and
LSEQ), so a fold places a row's chars by key whatever
else landed in the gap since. The fold names each insert by both its origins and a side at its
author's view, after [FugueMax](https://arxiv.org/abs/2305.00583), and orders a gap by origin, side
and id, so the same rows fold to one order in any arrival order
(`docs/spec/fields/conflicts.yaml`, Origins).

What decides a conflict is not this machinery but the deployment's run of the same mutation:
[the CAS model](../cas.md) (`docs/spec/fields/merge.yaml`, Merged, Head).

## Where it sits

- **Depends on:** `value`, `rustc-hash`.
- **Used by:** `storage` (the device's field log and held fields), `remote` (records, writers,
  kinds), the bench crates and `tools/derive`.

## Main types

| Type                              | Role                                                                                   |
| --------------------------------- | -------------------------------------------------------------------------------------- |
| `chunk::fold::Fold`               | the chunk core's fold of records' ops over a container's chunks, and its view and diff |
| `chunk::router::Router`           | a container's incarnations in order                                                    |
| `chunk::key::Key`, `chunk::mint`  | keys, runs and authors, and the mint between two neighbours                            |
| `chunk::op::Op`, `chunk::op::Row` | a record's ops and the row a push carries them in                                      |
| `fold::Fold`                      | the order-free fold of a field's rows: `write`, `settle`, `apply`, `value`, `encode`   |
| `fold::Row`, `fold::Frontier`     | a logged row and the rows it stands on                                                 |
| `Diff`, `Base`                    | the write law: the edits between the base a write was made on and the value written    |
| `Edit`, `Change`, `Path`, `Step`  | the write law's edits, each a change at a container's path                             |
| `Id`, `Writer`, `Key`             | 25-byte ids, 17-byte writers, Convex's index sort key                                  |
| `Fits`                            | Convex's bounds, checked before work grows with a value                                |
| `Tree`                            | a counted B+ tree of runs: the fold's positions and the device's held view             |
| `room::Header`, `room::Rank`      | a room frame's header and the rank it alone derives, `(era, depth, author, turn, op)`  |
| `room::Marks`, `room::stand`      | a fold unit's marks a room author, and a cell's standing reset the record floor leaves |

## Invariants

- **Positions**: `docs/spec/fields/conflicts.yaml`.
- **The write law and model A**: Kinds and Merge (`docs/spec/fields/kinds.yaml`, `docs/spec/fields/merge.yaml`). A record past the
  protocol's command bound is refused `limitExceeded` and writes nothing.
- **Ids and widths**: Ids (`docs/spec/fields/ids.yaml`, Owner),
  Fields limits (`docs/spec/runtime/limits/fields.yaml`).
- **The field log**: `docs/spec/fields/log.yaml`.

## Where the cost lives

- **Chunks:** a write touches the chunks its keys route to and the router; a chunk past its
  bound is re-keyed, so no chunk grows with the field.
- **Tree:** a counted B+ tree, 32 children a node; a position is one descent and an insert
  touches one path.
- **Copy on write:** a tree's slots clone by reference count (`shared`); a write copies a
  logarithmic path.
- **Gates:** `bench-merge merge chunk laws` and `bench-merge merge fold laws` count each engine's paths at N
  and 10N (`packages/embedded/bench/SPEC.md`).

## Further reading

- [The Art of the Fugue](https://arxiv.org/abs/2305.00583), Weidner and Kleppmann, IEEE TPDS 2025: FugueMax, the fold's placement rule.
- [The Ubiquitous B-Tree](https://doi.org/10.1145/356770.356776), Comer, ACM Computing Surveys 1979: the tree the fold's positions and the held view are built on.
- [Collaborative fields](../../features/collaborative-fields.md) for how an application uses them.
