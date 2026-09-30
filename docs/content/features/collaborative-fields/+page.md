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
| `e.set(member)`           | an array                                      | members added and removed                                    |
| `e.doc(projection)`       | an object                                     | key by key; a key typed as a nested kind merges by that kind |
| `e.list(item)`            | items with `_id`, or plain values             | inserts, removals and moves                                  |
| `e.tree(node)`            | nodes with `_id` and `children`               | inserts, removals, moves and new parents                     |
| `e.cell(value)`           | any value                                     | replaced whole                                               |

A list or tree item carries the engine's identity as `_id`, as a Convex document carries its own:
write an item without `_id` to add it, leave one out to remove it, and reorder the array to move.

A write of a whole collaborative value replaces what concurrent writers did unless the writer's
view includes it, so a long-lived editor must apply remote changes before it writes, or write only
its own edit since the value it last applied.

Large documents are normalized the Convex way: keep each block in a row of its own with its own
rich text, keep the order in an `e.list(v.id("blocks"))`, and read the blocks with an ordinary
paginated query. Offline, a mutation runs on the device and its change merges when it syncs; a
scheduled or internal mutation writes the same way on the deployment.
