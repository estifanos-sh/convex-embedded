---
title: Collaborative fields
description: Collaborative fields are columns you read and write like any other; their schema kind decides how concurrent writes merge.
---

A collaborative field is a column. A query returns it like any other field, and a mutation writes
it with `ctx.db.insert`, `ctx.db.patch` or `ctx.db.replace`. The schema kind decides only how two
writers' changes merge: the engine works out what a mutation changed and merges that change with
everyone else's, so concurrent edits merge instead of overwriting. An argument typed `e.text()` or
`e.rich()` and written whole, as `title` is below, is compared with the field as the page last
showed it when it made the call. Every other value, one the handler built or a `v.string()`
argument written whole, is compared with the field as the handler read it.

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
  args: { id: v.id("documents"), title: e.text() },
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

A [sealed field](./sealed-fields.md) (`e.sealed`) holds a plain value and is no kind: no
kind nests inside one.

Every kind is a field of its own, and every kind nests as a key of an `e.object`, a list item or a
tree node; a plain key beside them is replaced whole, the last write standing. Offline, a mutation runs on the device
and its change merges when it reaches the deployment; a scheduled or internal mutation writes the
same way on the deployment. When the deployment's run of the mutation writes the field differently
from the device's run, the deployment's write stands and the device keeps what it showed as a
`replaced` revision ([the CAS model](../architecture/cas.md)).

### A save that waits must send the text it started from

A mutation called as the user types can send the whole text in an `e.text()` or `e.rich()`
argument. When the device runs the call, it keeps any change the page has not been shown yet. A
call the device cannot run, such as one that reads a row it does not hold, runs on the deployment
instead. Today that run compares the whole text with the deployment's newest text, so it can delete
such a change. This is a known fault, and
sending two texts, as below, avoids it.

A save that waits is different: a debounced save, or one made after an `await`. Say Ana types, and
her editor will save half a second later. Before it does, her page is shown a word Ben typed. The
save then sends her older text, without Ben's word, from a page that has shown it, so the engine
reads the missing word as a deletion and **deletes Ben's word for everyone**.

Send two texts instead: the one the edit started from, and the one the editor shows now. The
handler lays the difference between them onto the text it reads:

```ts
export const editTitle = replicated.mutation({
  args: { id: v.id("documents"), base: v.string(), title: v.string() },
  handler: async (ctx, { id, base, title }) => {
    const document = await ctx.db.get(id);
    if (document === null) throw new ConvexError({ code: "NOT_FOUND", id });
    await ctx.db.patch(id, { title: rebase(document.title, base, title) });
  },
});
```

`rebase(current, base, next)` is the application's own function, not part of the package: it finds
what changed from `base` to `next` and makes that change in `current`. The notes app has one to
copy in `demos/notes/lib/title.ts`. Its title and block editors send both texts on every keystroke
(`editTitle` in `demos/notes/convex/pages.ts`, `type` in `demos/notes/convex/blocks.ts`).

`base` is the text the editor showed when the edits now waiting began: the text the last save sent
or, if the editor has since taken text from the query, that text. Take text from the query only
when no typed text is waiting to be saved.

## Limits

Embedded states its limits and refuses a write past one with a typed error; it never splits,
truncates or retries the write. The error is the same on the device and on the deployment: a
`ConvexError` with `data.code` (and `data.refusal`). A refused mutation writes nothing, authors no change, and spends
nothing of the field's history, so the application decides what to do instead: split a long paste
into several mutations, or keep a large body in rows of its own.

| Limit                                                                                                                                                                                            | Past it                                          |
| ------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------------ | ------------------------------------------------ |
| A mutation's write compiles to at most 256 changes across every field it writes, its nested `runMutation` calls' included                                                                        | `EMBEDDED_INADMISSIBLE`, refusal `limitExceeded` |
| A field's value holds at most 1024 fields per object, 8192 items per array, and 1 MiB as Convex measures a value                                                                                 | `EMBEDDED_INADMISSIBLE`, refusal `limitExceeded` |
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

- [The CAS model](../architecture/cas.md), how the deployment decides a collaborative write.
- [Guarantees](./guarantees.md#collaborative-writes-model-a), each outcome per field kind.
- [The sequence crate](../architecture/crates/sequence.md), the merge engine behind every kind.
