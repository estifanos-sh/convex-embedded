---
title: Collaborative fields
description: Collaborative fields are columns you read and write like any other; their schema kind decides how concurrent writes merge.
---

# Collaborative fields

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
    body: e.doc(v.object({ blocks: v.optional(e.list(v.id("blocks"))) })),
  }),
  blocks: replicatedTable({
    documentId: v.id("documents"),
    content: e.text({ marks: true }),
  }).index("by_documentId", ["documentId"]),
});

export const rename = replicated.mutation({
  args: { id: v.id("documents"), title: v.string() },
  handler: async (ctx, { id, title }) => {
    await ctx.db.patch(id, { title });
  },
});
```

| Kind                      | Value                                         | A write merges as                                            |
| ------------------------- | --------------------------------------------- | ------------------------------------------------------------ |
| `e.text()`                | a string                                      | character inserts and removals                               |
| `e.text({ marks: true })` | `{ text, marks: { from, to, key, value }[] }` | characters, then each mark over the characters it changed    |
| `e.count()`               | a number                                      | the difference added                                         |
| `e.set(member)`           | an array, in Convex's value order             | members added and removed                                    |
| `e.doc(projection)`       | an object                                     | key by key; a key typed as a nested kind merges by that kind |
| `e.list(item)`            | items with `_id`, or plain values             | inserts, removals and moves                                  |
| `e.tree(node)`            | nodes with `_id` and `children`               | inserts, removals, moves and new parents                     |
| `e.cell(value)`           | any value                                     | replaced whole                                               |

A list or tree item carries the engine's identity as `_id`, as a Convex document carries its own:
write an item without `_id` to add it, leave one out to remove it, and reorder the array to move.

The diff is taken against the field as the mutation finds it, not against what the caller last
saw. A change the device has not received yet is never overwritten: it merges. But a long-lived
editor that writes back its whole value from an older view removes what other writers added since
it last applied, so it applies remote changes before it writes, or writes only its own edit since
the value it last applied.

Large documents are normalized the Convex way: keep each block in a row of its own with its own
rich text, keep the order in an `e.list(v.id("blocks"))`, and read the blocks with an ordinary
paginated query. Offline, a mutation runs on the device and its change merges when it syncs; a
scheduled or internal mutation writes the same way on the deployment.

**The stale-view hazard.** The diff is taken against what the mutation read, not against what the
caller last saw. A long-lived editor that sends its whole text, computed from a view older than
the field, writes that old view back and removes what other writers added since. Send the edit
instead (the text the editor started from and the text it shows now, rebased in the mutation onto
the field as it stands), or apply incoming changes before writing. The demo's `editTitle`
mutation (`demos/app/convex/documents.ts`) does the rebase.

## Limits

Embedded states its limits and refuses a write past one with a typed error; it never splits,
truncates or retries the write. The error is the same on the device and on the deployment: an
`EmbeddedError` with `code` (and `refusal`) on the device, a `ConvexError` with `data.code` (and
`data.refusal`) on the deployment. A refused mutation writes nothing, authors no change, and spends
nothing of the field's history, so the application decides what to do instead: split a long paste
into several mutations, or keep a large body in rows of its own.

| Limit                                                                                                                | Past it                                                 |
| -------------------------------------------------------------------------------------------------------------------- | ------------------------------------------------------- |
| One text insertion holds at most 65,536 characters (Unicode scalar values)                                           | `EMBEDDED_INADMISSIBLE`, refusal `limitExceeded`        |
| One removal or mark covers at most 65,536 characters                                                                 | `EMBEDDED_INADMISSIBLE`, refusal `limitExceeded`        |
| A mutation's write of one field compiles to at most 256 changes (inserts, removals, members, keys, moves)            | `EMBEDDED_INVALID_ARGUMENT`                             |
| A field's value holds at most 1024 fields per object, 8192 items per array, and 1 MiB of JSON                        | `EMBEDDED_INADMISSIBLE`, refusal `limitExceeded`        |
| A row is one Convex document, held to Convex's document limits (1 MiB, 1,024 top-level fields, 16 levels)            | `EMBEDDED_INVALID_ARGUMENT`, with Convex's message      |
| A set member matches the member validator `e.set(member)` declares                                                   | `EMBEDDED_INADMISSIBLE`, refusal `memberSchemaMismatch` |
| A value of the kind's shape: a string for text, an integer for a count, an array for a set, an object for a document | `EMBEDDED_INVALID_ARGUMENT`                             |

A text diff is at most one insertion and one removal per changed run, so a write that replaces
more than 65,536 characters in one place, such as a paste, is refused; a write of the same text in
smaller steps is not.
