---
title: Collaborative fields
description: Author atomic field updates through typed plans and apply them through authorized Convex functions.
---

# Collaborative fields

Declare a field with `e.doc`, `e.text`, `e.count`, or `e.set`. Collaborative
fields cannot be overwritten with ordinary `patch` or `replace` calls.

An application exposes two functions per editable field:

1. An authorized query returns the fixed field capability.
2. An authorized mutation rechecks access and forwards one opaque update with
   `ctx.db.merge.apply`.

```ts
import { docField } from "@estifanos-sh/convex-embedded/server";
import { v } from "convex/values";

import { replicated } from "./embedded";

export const body = replicated.query({
  args: { id: v.id("documents") },
  returns: v.object({
    field: v.string(),
    kind: v.literal("docField"),
    rowId: v.string(),
    table: v.string(),
  }),
  handler: async (ctx, { id }) => {
    const document = await ctx.db.get(id);
    if (!document) throw new Error("Document not found.");
    return docField<typeof document.body>("documents", id, "body");
  },
});

export const bodyApply = replicated.mutation({
  args: { id: v.id("documents"), update: v.bytes() },
  returns: v.null(),
  handler: async (ctx, { id, update }) => {
    if (!(await ctx.db.get(id))) throw new Error("Document not found.");
    await ctx.db.merge.apply("documents", id, "body", { update });
    return null;
  },
});
```

Open the field with those generated references:

```ts
const body = await client.doc({
  args: { id },
  capability: api.documents.body,
  apply: api.documents.bodyApply,
});

await body.group.create((group) => {
  group.map.assign({
    target: group.root,
    key: "title",
    value: "Draft",
  });
});

await body.close();
```

`group.create` builds one synchronous typed plan and sends it to the storage
binding as one atomic group. Plan symbols resolve in the returned receipt; they
are not raw operation identities or update bytes. The browser uses the same
worker-owned WASM storage instance for field execution as it uses for queries
and mutations. Storage owns the durable `replicaId` and creates the per-field
`actorId`; neither is part of the application API. The remote driver advances
its internal progress watermark after accepted work.
