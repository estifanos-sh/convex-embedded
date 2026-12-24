---
title: Revisions
description: Keep, list, restore and remove the states of a replicated row, the writes the deployment refused among them.
---

`revisions(table)`, from the module's generated builders (`convex/_embedded/<module>.ts`), returns the revision helpers of a replicated table.
They are not functions of their own: the application calls them from inside its own replicated
queries and mutations, after checking that the caller may reach the row, as it checks any other
read or write.

The demo keeps the revisions of its pages (`history` is `revisions("pages")`):

<!-- sample: demos/notes/convex/rev.ts -->

```ts
/** What a page of one page's revisions is read by. */
const paged = { id: v.id("pages"), paginationOpts: paginationOptsValidator };

/** The page's space, once the caller holds `role` in it. */
async function reach(ctx: QueryCtx, id: GenericId<"pages">, role: "viewer" | "editor") {
  const page = await ctx.db.get(id);
  if (page === null) throw new ConvexError({ code: "NOT_FOUND", id });
  await member(ctx, page.space, role);
  return page.space;
}

export const get = replicated.query({
  args: { id: v.id("pages"), revId: v.string() },
  returns: v.union(revisionResult, v.null()),
  handler: async (ctx, { id, revId }) => {
    await reach(ctx, id, "viewer");
    return await history.get(ctx, id, revId);
  },
});

/** A page's revisions, newest first: its savepoints, and every write of it that was refused. */
export const list = replicated.query({
  args: paged,
  handler: async (ctx, { id, paginationOpts }) => {
    await reach(ctx, id, "viewer");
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
  whatever other writers changed since and the restore is itself undoable. A list item or tree
  node dropped since comes back as a new item under a fresh `_id`; one still held is moved. A
  revision that records the row deleted (`deleted: true`) deletes it. It replicates as the
  mutation that called it.
- `remove(ctx, id, revId)` deletes a retained revision; the active one stays. Nothing else
  deletes one.

## Rejected writes

`list` and `get` include every write the deployment did not apply as the device made it. A device
keeps one revision per row such a write touched: the row's whole after-image as the device showed
it, with the write's `mutationId` and origin `rejected`, or `replaced` where the deployment applied
the write but not as its device showed it.

- A write the deployment refused also carries its `code` (`EMBEDDED_REJECTED`,
  `EMBEDDED_INADMISSIBLE` or `EMBEDDED_REPLAY_RECLAIMED`) and the `ConvexError` `data` the handler
  threw (`{ refusal: "limitExceeded" }` for an inadmissible write). It is kept on its device alone,
  never stored on the deployment, which would then hold what it denied. One with
  `EMBEDDED_REPLAY_RECLAIMED` may have been applied: the deployment no longer holds its answer.
- A write whose collaborative part the deployment's run wrote differently (a Head, or a `none`) is
  kept with origin `replaced` and no code: it was saved, so it is no refusal ([the CAS model](../architecture/cas.md)).
- A call the deployment decides, refused after its app relaunched with no caller left to hear it,
  wrote no row, so it is kept as a revision of the call itself (`subject: "call"`): its function
  `path`, its `mutationId`, its typed `code`, and `data` holding its `args` and `failure`.
  A call that has a sealed argument or opened a sealed value keeps its failure's code alone, since
  the error may quote the value.
  A row's revision carries `subject: "row"`.
- A write made before the device emptied its store is pushed again from the call alone. If the
  deployment refuses it, one of its rows' revisions also carries `call`, its function `path` and
  `args`, since the row's value can't show what was typed into a collaborative field.

`revisions.refused.list(ctx, paginationOpts)` pages the places where this device's signed-in user
has refusals they have not dismissed, newest first: one item per page (a row's `e.scope`, else the
row) with the newest refusal there, and one per refused call, each `{ place, refusal }`. Ten thousand
refused keystrokes on one page are one item, read as one. A refusal may stand on a page its reader
has lost since, so leave a row's `value` out of a list like this one, and a `call`'s `args` where your
app passes values it read.

- `revisions.refused.at(ctx, place, paginationOpts)` pages every refusal at one place, newest first,
  dismissed or not. Each carries what was typed, and one whose row was deleted since is listed too,
  which no row's `list` can reach. Show it where a page shows its history, and check access to the
  place first: a refusal's `value` is the row whole, what others wrote in it included, and its
  reader may have lost the page since.
- `revisions.refused.get(ctx, place)` returns the item `list` shows for one place, or `null` once it
  has nothing left to show, one lookup, so a page's own banner and Home's card read the same fact.
- `revisions.refused.remove(ctx, revId)` takes the `revId` of the refusal you showed and clears its
  place, unless a newer refusal arrived there since. It deletes nothing: `at` still lists every
  refusal. A cleared place shows again when another write there is refused, when you `remove` the
  refusal you dismissed and an older one is behind it, or when your deployment refuses the call that
  dismissed or removed it.

Find a refused write through `revisions.refused`, never by walking the rows it may be on: a query
that walks rows and does not return them shows the deployment's answer, and the deployment holds no
refusal.

They read offline and reactively, and a page of a query that lists them discloses them. A
revision stays until the application `remove`s it.

## Errors

Every helper throws a `ConvexError` whose `data.code` is `EMBEDDED_INVALID_ARGUMENT` for an id of
another table. Beyond that: `create` and `restore` throw it for a missing row, `restore` also for a
missing revision and for a row since deleted (its revisions stay readable), and `get` returns `null` for a missing row or revision, `list` an empty page for
a missing row, and `remove` returns `null` for an unknown revision (it throws for the active one).
A revision is one Convex document: one whose row's value comes within 325 bytes and twice the table's
name of 1 MiB is refused `EMBEDDED_INADMISSIBLE` (`limitExceeded`) and writes nothing. All of them work offline.

## Further reading

- [The CAS model](../architecture/cas.md), why a write is applied, merged or kept as a revision.
- [Guarantees](./guarantees.md#plain-writes-and-revisions), the settlement each revision
  records.
