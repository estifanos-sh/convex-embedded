---
title: Revisions
description: Retain, restore, and explicitly remove document versions behind application authorization.
---

# Revisions

A revision is a retained, restorable after-image of one Convex document. It is
not the replication compare-and-swap mechanism and it is not a CRDT compaction
record. A conflict may retain a revision; an app can explicitly create one.
Retention and cleanup policy always belong to the application. The component
does not create, remove, restore, or schedule revisions automatically.

## Authorize the durable resource

Every revision operation goes through an app-authored wrapper around
`components.embedded.rev.*`. The wrapper authorizes the request, and a restore
uses ordinary `ctx.db` operations to update the live row in the same
transaction.

```ts
export const create = remote.mutation({
  args: { id: v.id("documents") },
  handler: async (ctx, { id }) => {
    const document = await requireOwnedDocument(ctx, id);
    const { _id, _creationTime, ...value } = document;
    return await ctx.runMutation(components.embedded.rev.create, {
      table: "documents",
      rowId: id,
      value,
      deleted: false,
    });
  },
});

export const restore = remote.mutation({
  args: { id: v.id("documents"), revId: v.string() },
  handler: async (ctx, { id, revId }) => {
    await requireOwnedDocument(ctx, id);
    const revision = await ctx.runMutation(components.embedded.rev.restore, {
      table: "documents",
      rowId: id,
      revId,
    });
    if (revision.deleted) await ctx.db.delete(id);
    else await ctx.db.replace(id, revision.value);
  },
});
```

`requireRevisionAccess` cannot rely only on `ctx.db.get(id)`. Once a live
document has been deleted, its retained revisions still exist and need the same
authorization boundary. Keep a durable app-owned access record, such as a
`documentAccess` row keyed by document id, until all retained revisions have
been removed. Use it for `get`, `list`, and `remove`; it is also the policy
source for scheduled maintenance. A normal `restore` wrapper should require a
live row unless the app defines explicit resurrection semantics.

## Component surface

The hosted component exposes:

- `components.embedded.rev.create({ table, rowId, value, deleted })`
- `components.embedded.rev.get({ table, rowId, revId })`
- `components.embedded.rev.list({ where, paginationOpts })`
- `components.embedded.rev.restore({ table, rowId, revId })`
- `components.embedded.rev.remove({ table, rowId, revId, numItems })`

`get` returns one revision or `null`. `list` accepts an optional `where` filter
and Convex `paginationOpts`, returning exactly `{ page, isDone, continueCursor
}`. A row selector is `{ table, rowId }`; add `status: "retained"` when
selecting maintenance candidates. `restore` makes the selected revision active
and returns the stored document value for the app wrapper to apply.

`remove` never removes the active revision. It is bounded because a revision can
refer to CRDT state. Call it with a positive `numItems` and repeat until it
returns `{ isDone: true }`. A partially completed removal already hides the
revision: from the first page onward `get` returns `null` and `list` omits it,
so no revision is ever readable once any of its bytes have been released. Keep
calling `remove` with the same identity until `{ isDone: true }`; it is
idempotent, and a call with nothing left returns `{ deleted: 0, isDone: true }`.

## Compose cleanup with Convex scheduling

Use ordinary Convex scheduling for app policy. A request path authorizes the
caller, then schedules an app-owned function. The scheduled function performs
one bounded removal, rechecks the durable access record, and schedules itself
again only when there is remaining work.

```ts
export const removeRetainedRevision = internalMutation({
  args: { id: v.id("documents"), revId: v.string() },
  handler: async (ctx, { id, revId }) => {
    const access = await ctx.db
      .query("documentAccess")
      .withIndex("by_document", (q) => q.eq("documentId", id))
      .unique();
    if (!access?.retentionEnabled) return;

    const result = await ctx.runMutation(components.embedded.rev.remove, {
      table: "documents",
      rowId: id,
      revId,
      numItems: 64,
    });
    if (!result.isDone) {
      await ctx.scheduler.runAfter(0, internal.revisions.removeRetainedRevision, { id, revId });
    }
  },
});
```

A cron can find eligible access records and schedule that same function. This
leaves authorization, tenant quotas, and retention rules in application code,
while Convex owns execution, retries, and the schedule.
