---
title: Collaborative fields
description: Edit collaborative fields inside your own mutations, at stable positions, with the identities each edit returns.
---

# Collaborative fields

Declare a field with `e.doc`, `e.text`, `e.count`, or `e.set`. Collaborative
fields cannot be overwritten with ordinary `patch` or `replace` calls: a
mutation edits one with `ctx.db.field(table, id, field)`.

```ts
import { v } from "convex/values";

import { replicated } from "./embedded";

export const retitle = replicated.mutation({
  args: { id: v.id("documents"), text: v.string() },
  handler: async (ctx, { id, text }) => {
    if (!(await ctx.db.get(id))) throw new Error("Document not found.");
    const title = ctx.db.field("documents", id, "title");
    const { id: write } = await title.insert({ at: { type: "end" }, text });
    await ctx.db.patch(id, { updatedAt: Date.now() });
    return { write };
  },
});
```

The editor's verbs are the field's authoring verbs: `insert`, `retract`, and
`mark.assign` on a text; `add` on a count; `add` and `retract` on a set;
`assign` and `retract` on a document's root map, with a noun per container
kind (`ctx.db.field(...).text()`, `.sequence.insert(...)`, `.tree.move(...)`)
for what the document holds. `group.visibility.assign` shows or hides an
earlier group of the field's writer.

All of a mutation's edits to one field are one atomic group, committed with the
mutation's row writes or not at all. A mutation that throws edits nothing. A read
of the row later in the same mutation sees the edits made so far.

## Identities

A verb returns the identities it names, as `ctx.db.insert` returns an id: an
insertion's operation, an element or node and the placement it stands at, a
container it created. A later edit in the same mutation targets or anchors on
it, and the mutation may return it. The client's mutation result carries it:
offline the result resolves at once, and when the deployment replays the
mutation it returns the same identity.

## Positions

Every write names a stable position, never an index: `start`, `end`, or
`before` / `after` a scalar, element, or placement. An application holding an
index turns it into a position with the field's read API, `locate`, available
in queries and mutations alike:

```ts
export const cut = replicated.mutation({
  args: { id: v.id("documents"), index: v.number() },
  handler: async (ctx, { id, index }) => {
    const title = ctx.db.field("documents", id, "title");
    const at = await title.locate({ index });
    if (at === null) return null;
    return await title.retract({
      scalars: [{ operationId: at.id.operationId, scalarOffset: at.id.scalarOffset, count: 1 }],
    });
  },
});
```

`locate` reads the field as it stood before the mutation's edits. A replayed
mutation whose field moved since it located is rebased, like any other read.

## Reading a field on the client

A client opens a field to read and observe it with an authorized query that
returns the field's capability:

```ts
import { docField } from "@estifanos-sh/convex-embedded/server";

export const body = replicated.query({
  args: { id: v.id("documents") },
  handler: async (ctx, { id }) => {
    const document = await ctx.db.get(id);
    if (!document) throw new Error("Document not found.");
    return docField<typeof document.body>("documents", id, "body");
  },
});
```

```ts
const body = await client.doc({ query: api.documents.body, args: { id } });
```

Every edit goes through the application's own mutations, which check access
again.

## Hosted jobs

A mutation no device ran (an internal or scheduled mutation, a cron, or an
action through `ctx.runMutation`) edits with the same `ctx.db.field`, as the
field's hosted writer, in the mutation's own transaction. Its idempotency is the
mutation's own: Convex runs a scheduled mutation once. A hosted job locates a
text's scalars the same way; a mark, a move, a requirement, a basis, an
insertion before a tree node, the end of a tree the edit did not create, and a sequence's `locate` are device-only and
refused `EMBEDDED_UNSUPPORTED` there.

Storage owns the durable `replicaId` and creates the per-field `actorId`;
neither is part of the application API.
