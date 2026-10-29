---
title: Revisions
description: Keep, list, restore and remove the states of a replicated row, the writes the deployment refused among them.
---

# Revisions

`revisions(table)`, from `defineEmbedded`, returns the revision helpers of a replicated table.
They are not functions of their own: the application calls them from inside its own replicated
queries and mutations, after checking that the caller may reach the row, as it checks any other
read or write.

The demo keeps the revisions of its documents (`history` is `revisions("documents")`):

<!-- sample: demos/notes/convex/rev.ts -->

```ts
// The demo's access rule: every document is shared, so a caller may reach the revisions of any
// document that exists. An application with owners checks them where each handler checks this.
export const get = replicated.query({
  args: { id: v.id("documents"), revId: v.string() },
  returns: v.union(revisionResult, v.null()),
  handler: async (ctx, { id, revId }) => {
    if ((await ctx.db.get(id)) === null) throw new Error("Document not found.");
    return await history.get(ctx, id, revId);
  },
});

export const list = replicated.query({
  args: { id: v.id("documents"), paginationOpts: paginationOptsValidator },
  handler: async (ctx, { id, paginationOpts }) => {
    if ((await ctx.db.get(id)) === null) throw new Error("Document not found.");
    return await history.list(ctx, id, paginationOpts);
  },
});
```

Every helper takes `ctx` first and the row's `Id<table>`:

- `create(ctx, id)` keeps the row's values as they stand, collaborative ones as a read renders
  them (an empty or never-written required field is kept as its empty value, and an optional one
  no write has set is kept absent). A revision is named by the
  hash of that state, so one state of a row is kept once and has one `revId` on the device and
  the deployment.
- `list(ctx, id, paginationOpts)` returns a `PaginationResult` of the row's revisions, newest
  first, as `.paginate()` does, and refuses a cursor from another row; `get(ctx, id, revId)`
  returns one of them or `null`.
- `restore(ctx, id, revId)` patches a revision's values back over the row with `ctx.db.patch`,
  keeping the row as it stood as a `displaced` revision, so a collaborative field merges with
  whatever other writers changed since and the restore is itself undoable. It replicates as the
  mutation that called it.
- `remove(ctx, id, revId)` deletes a retained revision; the active one stays. Nothing else
  deletes one.

`list` and `get` include every write the deployment refused, kept on its device alone with origin
`rejected`, the refused write's `mutationId`, its `code` (`EMBEDDED_REJECTED`,
`EMBEDDED_INADMISSIBLE` or `EMBEDDED_REPLAY_RECLAIMED`) and the `ConvexError` `data` the handler
threw. A write whose collaborative part the deployment ran differently is kept the same way, with
no code. They read offline and reactively, and a page of a query that lists them discloses them.

Every helper throws a `ConvexError` whose `data.code` is `EMBEDDED_INVALID_ARGUMENT` for an id of
another table. Beyond that: `create` and `restore` throw it for a missing row, `restore` also for a
missing revision, and `get` returns `null` for a missing row or revision, `list` an empty page for
a missing row, and `remove` returns `null` for an unknown revision (it throws for the active one).
All of them work offline.
