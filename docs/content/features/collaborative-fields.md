---
title: Collaborative fields
description: Collaborative fields are columns you read and write like any other; their schema kind decides how concurrent writes merge.
---

A collaborative field is a column. A query returns it like any other field, and a mutation writes
it with `ctx.db.insert`, `ctx.db.patch` or `ctx.db.replace`. The schema kind decides only how two
writers' changes merge: the engine diffs the value a mutation writes against the field as the
mutation found it, and authors that change, so concurrent edits merge instead of overwriting.

```ts
const schema = defineEmbeddedSchema({
  documents: replicatedTable({
    title: e.text(),
    views: e.count(),
    tags: e.set(v.string()),
    body: e.list(v.id("blocks")),
  }),
  blocks: replicatedTable({
    documentId: v.id("documents"),
    content: e.rich(),
  }).index("by_documentId", ["documentId"]),
});

export const rename = replicated.mutation({
  args: { id: v.id("documents"), title: v.string() },
  handler: async (ctx, { id, title }) => {
    await ctx.db.patch(id, { title });
  },
});
```

| Kind               | Value                                         | A write merges as                                                                   |
| ------------------ | --------------------------------------------- | ----------------------------------------------------------------------------------- |
| `e.text()`         | a string                                      | character inserts and removals                                                      |
| `e.rich()`         | `{ text, marks: { from, to, key, value }[] }` | characters, then each mark over the characters it changed                           |
| `e.count()`        | a number                                      | the difference added                                                                |
| `e.set(member)`    | an array, in Convex's value order             | members added and removed                                                           |
| `e.object(fields)` | an object                                     | key by key: a key typed as a kind merges by that kind, any other key replaced whole |
| `e.list(item)`     | items with `_id`, or plain values             | inserts, removals and moves                                                         |
| `e.tree(node)`     | nodes with `_id` and `parent`, in pre-order   | inserts, removals, moves and new parents                                            |

A list or tree item carries the engine's identity as `_id`, as a Convex document carries its own:
write an item without `_id` to add it, leave one out to remove it, and reorder the array to move.

A tree is one array, read in pre-order: each node names its parent's `_id` as `parent`, a root
names none. A write names a parent the same way, or by the parent's index in the written array when
the parent is new in the same write. A write may list its nodes in any order, siblings keeping the
order written, and a tree has no depth of its own to limit:

```ts
await ctx.db.patch(id, {
  outline: [{ title: "Plan" }, { title: "Step one", parent: 0 }, ...held],
});
```

Large documents are normalized the Convex way: keep each block in a row of its own with its own
rich text, keep the order in an `e.list(v.id("blocks"))`, and read the blocks with an ordinary
paginated query. The list is the recommendation because concurrent offline reorders merge. Keep
the order in a row of its own too, apart from the fields people type into, as the notes demo keeps
each block's children in an `orders` row: an edit that inserts a block and places it writes two
rows in one transaction, and a keystroke writing the same row would conflict with it, as two
plain Convex mutations writing one document do.

Its cost is that of any Convex array field: a handler that reads the list reads all of it, so the
cost of a mutation that does grows with the list, and the
list holds at most 8,192 items ([Convex's limits](https://docs.convex.dev/production/state/limits)).
For a collection larger than that, or one whose handlers should not read it whole, order the rows
by a key of their own (a number or a fractional string in an indexed field) and read them with an
index; the choice is the application's, and what it gives up is the merged reorder: a row's key is
a plain column, so concurrent moves of one row behave as plain Convex does: each move runs again
on the deployment in arrival order and the last one stands, and a device whose move ran on a
different order than it showed shows the deployment's row once the move settles.

A [sealed field](/features/sealed-fields) (`e.sealed`) holds a plain value and is no kind: no
kind nests inside one.

Every kind is a field of its own, and every kind nests as a key of an `e.object`, a list item or a
tree node; a plain key beside them is replaced whole, the last write standing. Offline, a mutation runs on the device
and its change merges when it reaches the deployment; a scheduled or internal mutation writes the
same way on the deployment. When the deployment's run of the mutation writes the field differently
from the device's run, the deployment's write stands and the device keeps what it showed as a
`rejected` revision ([the CAS model](/architecture/cas)).

**The stale-view hazard.** The diff is taken against the field as the mutation finds it, not
against what the caller last saw, so a change the device has not received yet is never
overwritten: it merges. But a long-lived editor that sends its whole text, computed from a view older than
the field, writes that old view back and removes what other writers added since. Lay the edit
onto the view instead (the text the editor started from and the text it shows now, rebased onto
the field as the device holds it), or apply incoming changes before writing. The demos do the
rebase on the device (`demos/notes/lib/title.ts`) and call `editTitle`
(`demos/notes/convex/pages.ts`) with the whole title.

## Limits

Embedded states its limits and refuses a write past one with a typed error; it never splits,
truncates or retries the write. The code is the same on the device and on the deployment: an
`EmbeddedError` with `code` (and `refusal`) on the device, a `ConvexError` with `data.code` (and
`data.refusal`) on the deployment. A refused mutation writes nothing, authors no change, and spends
nothing of the field's history, so the application decides what to do instead: split a long paste
into several mutations, or keep a large body in rows of its own.

| Limit                                                                                                                                                                                            | Past it                                          |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------ |
| A mutation's write compiles to at most 256 changes across every field it writes, its nested `runMutation` calls' included                                                                        | `EMBEDDED_INADMISSIBLE`, refusal `limitExceeded` |
| A field's value holds at most 1024 fields per object, 8192 items per array, and 1 MiB as Convex measures a value                                                                                 | `EMBEDDED_INADMISSIBLE`, refusal `limitExceeded` |
| A field's value holds at most 8,192 list items and tree nodes in all, every list and tree in it together                                                                                         | `EMBEDDED_INADMISSIBLE`, refusal `limitExceeded` |
| A value inside a tree node nests within Convex's 16 levels, counting the document, the field's path, the tree's array and the node                                                               | `EMBEDDED_INADMISSIBLE`, refusal `limitExceeded` |
| An op spanning more than one character or item (a range delete, a mark) applies while the field holds at most 2 MiB of live characters and items; an insert or a one-character op always applies | `EMBEDDED_INADMISSIBLE`, refusal `limitExceeded` |
| A field's record on the device holds at most 268,435,455 characters, the most its index reaches                                                                                                  | `EMBEDDED_INADMISSIBLE`, refusal `limitExceeded` |
| One write of one field is at most 1 MiB as the deployment logs it (about 1,048,000 ASCII characters of text)                                                                                     | `EMBEDDED_INADMISSIBLE`, refusal `limitExceeded` |
| A row is one Convex document, held to Convex's document limits (1 MiB, 1,024 top-level fields, 16 levels)                                                                                        | `EMBEDDED_INADMISSIBLE`, refusal `limitExceeded` |
| A set member matches the member validator `e.set(member)` declares                                                                                                                               | `EMBEDDED_INVALID_ARGUMENT`                      |
| A value of the kind's shape: a string for text, `{ text, marks }` for rich text, a number changed by an integer for a count, an array for a set, list or tree, an object for an object           | `EMBEDDED_INVALID_ARGUMENT`                      |
| A list or tree `_id` the field holds, and a rich text whose insert carries no marks (`marks: []`; mark it in a later mutation)                                                                   | `EMBEDDED_INVALID_ARGUMENT`                      |
| A tree node's `parent` names a node of the write, not itself, and on no cycle                                                                                                                    | `EMBEDDED_INVALID_ARGUMENT`                      |

## Further reading

- [The CAS model](/architecture/cas), how the deployment decides a collaborative write.
- [Guarantees](/features/guarantees#collaborative-writes-model-a), each outcome per field kind.
- [The sequence crate](/architecture/crates/sequence), the merge engine behind every kind.
