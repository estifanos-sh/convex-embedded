# Kinds

What a write to a collaborative field authors, per kind: the write law.

## Nouns

`sequence` (`crates/sequence`, `src/sequence`) replicates one field: a typed root of `text` (marks
optional), `list`, `tree`, `map` (`doc`), `set`, `count` and `cell` containers. A `record` is one
replica's atomic write of every field one mutation writes; an `edit` one change at a container's
`path`, positional on the view it was authored on; an `entry` one place in a field's log, its `seq`
its commit's ordinal; an `op` one canonical change, positional at the state before it, carrying the
ids it expects; a `writer` authors records; an `Id` (writer, clock) names what it minted. None is
application surface.

## Scalars

Text indexes count Unicode scalar values.

## Plain

A collaborative field is a plain column: returned by queries, written by `ctx.db.insert`, `patch` or
`replace`, with no field API (`ctx.db.field`, positions, `locate`, `client.doc`); its kind decides
only how concurrent writes merge.

## Diff

A write authors the diff of the written value against its base `B`:

| Kind              | Value                                         | Edits                                                                                                                                                                                                                             |
| ----------------- | --------------------------------------------- | --------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------- |
| `text`            | string                                        | prefix and suffix trimmed; the window is a `Delete` of the base's scalars then an `Insert` of the value's, at the prefix's rank                                                                                                   |
| `text` with marks | `{ text, marks: { from, to, key, value }[] }` | the text diff, then per key each maximal run whose written mark differs from what renders after it (the base's marks on kept characters, none on inserted ones): a `Mark` of the value, or none (retracting), over a framed range |
| `count`           | number                                        | a `Count` of value minus base, an integer (`EMBEDDED_INVALID_ARGUMENT` otherwise); none when equal                                                                                                                                |
| `set`             | array                                         | `Remove` of dropped members, then `Add` of new ones, by Convex's index key (`key.rs`, convex-backend `sorting.rs`), rendered in Convex's value order                                                                              |
| `map`, `doc`      | object                                        | `Assign` per changed plain key (by `Value::encode`), `Unset` per dropped key; a plain value replaced whole, a nested-kind key diffed by its kind (a dropped nested cell cleared)                                                  |
| `cell`            | any                                           | a `Cell` when it differs                                                                                                                                                                                                          |
| `list`            | array of objects                              | identity by reserved `_id`: a new item placed after its predecessor (else first), a dropped one retracted, only items outside the base's longest ordered run moved (LIS, O(n log n)); other keys as a map                         |
| `tree`            | array of objects with `children`              | the list law per sibling array; a changed parent is a move, a dropped `_id` retracts its subtree                                                                                                                                  |

## Ports

The diff's two ports, held byte for byte by `--race merge`: the device's (`crates/sequence/src/diff.rs`),
reading the overlay a container at a time (`Base`) as `crates/storage/src/fields` authors a record,
and the deployment's (`packages/embedded/src/sequence/diff.ts`), reading its `B` the same way to
compile a record's run (`component/sequenced/compile.ts`).

## Values

A list of plain values (`e.list(v.id("blocks"))`) is its own identity under the list law, a value
held twice told apart by occurrence.

## Opaque

An `_id` is opaque (`Id::text`): read and written back, never built or parsed; one the base lacks is
`EMBEDDED_INVALID_ARGUMENT`, and every new `_id` is assigned at commit, carried by the next read.

## Nesting

A `doc` declares nested kinds in its projection validator, every other value plain; `e.list`, `e.tree`
and `e.cell` nest only in an `e.doc` (`EMBEDDED_DEFINITION` otherwise, `src/schema/define.ts`), while
`e.text`, `e.count` and `e.set` also stand alone.

## Marks

A mark covers exactly the characters its writer marked; a character inserted beside it later is
unmarked unless its own writer marks it.

## Rich

A rich text is `{ text, marks }`; its insert seeds characters alone (`EMBEDDED_INVALID_ARGUMENT` with
marks).

## Normalized

There are no paged fields: a large document is rows of a blocks table, each its own rich text, ordered
by an `e.list(v.id("blocks"))` on the parent and each block, read by a paginated query.

## Commands

A record holds at most 256 commands on both sides, its nested calls' writes counted; past that it is
`EMBEDDED_INADMISSIBLE` `limitExceeded` and writes nothing.

## Thrown

A mutation that throws on the device authors nothing.

## Schema

The replicated mutation holds the application schema, so a value its field cannot hold is
`EMBEDDED_INVALID_ARGUMENT` on both sides.

## Authorization

Every write is the application's own mutation, which checks access again; the deployment's run is the
one judge of what a record writes.
