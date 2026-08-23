---
title: CRDT fields
description: Model simple collaborative text or application-owned Loro documents, then maintain their history explicitly.
---

# CRDT fields

`e.text()`, `e.count()`, `e.set()`, and `e.loro()` are logical collaborative
values. Their only durable CRDT representation is immutable causal checkpoints
and effects; values materialized for a read are transient. CRDT fields cannot
be indexed.

Use `e.text()` for a collaborative string. It keeps the simple text model and
edits through `ctx.db.text.splice()`.

```ts
import { defineEmbeddedSchema, replicatedTable } from "@estifanos-sh/convex-embedded/schema";
import { e } from "@estifanos-sh/convex-embedded/values";
import { v } from "convex/values";

export default defineEmbeddedSchema({
  documents: replicatedTable({
    body: e.text(),
    owner: v.string(),
  }),
});
```

```ts
export const insertText = replicated.mutation({
  args: { id: v.id("documents"), index: v.number(), value: v.string() },
  handler: async (ctx, { id, index, value }) => {
    await requireCanEdit(ctx, id);
    await ctx.db.text.splice("documents", id, "body", {
      delete: 0,
      index,
      insert: value,
    });
  },
});
```

Text offsets are JavaScript UTF-16 indices and reject invalid scalar
boundaries. Intents in one mutation see the progressively updated value.

For large editors, keep page metadata separate and store each mutable block in
its own replicated row. Put a CRDT field on the block so reads, writes, and
materialization scale with selected blocks rather than with an entire page.

## Structural Loro documents

Use `e.loro(...)` when an editor binding needs a real `loro-crdt` `LoroDoc`,
for example `loro-prosemirror`. Its validator describes the logical value made
available to application code; it is not durable CRDT projection storage.

```ts
body: e.loro(v.object({ pm: v.optional(v.any()) }));
```

The application defines both authorization boundaries. The query returns only a
capability for an authorized field, and the mutation authorizes the submitted
update again. The component never grants arbitrary field access.

```ts
import { loroField } from "@estifanos-sh/convex-embedded/server";

export const body = replicated.query({
  args: { id: v.id("documents") },
  handler: async (ctx, { id }) => {
    const document = await ctx.db.get("documents", id);
    if (!document) throw new Error("NOT_FOUND");
    await requireCanEdit(ctx, id);
    return loroField("documents", id, "body", document.body);
  },
});
```

Provide `client.loro` an app-authored apply mutation that authorizes the same
field and forwards the opaque update to the CRDT writer.

`client.loro` opens that capability as a real application-owned `LoroDoc`. The
embedded worker stores and replicates updates; it does not bundle or own the
editor's Loro runtime.

```ts
import { LoroDoc } from "loro-crdt";

const body = await client.loro({
  capability: api.documents.body,
  apply: api.documents.bodyApply,
  args: { id },
  create: () => new LoroDoc(),
});

const doc = body.doc;
await body.flush();
```

`flush()` waits until updates observed before the call are durable locally.
Use `onDocument` to rebind an editor if an authoritative rejection replaces the
document identity, and `onStatus` to surface dirty or failed local writes.

## Explicit maintenance

The hosted component exposes four CRDT operations:

- `components.embedded.crdt.get({ table, rowId, field })`
- `components.embedded.crdt.list({ where, paginationOpts })`
- `components.embedded.crdt.compact({ table, rowId, field })`
- `components.embedded.crdt.remove({ table, rowId, field, expectedEpoch, numItems })`

`get` returns one field or `null`; `list` returns
`{ page, isDone, continueCursor }`. They expose field lifecycle state, including
kind, epoch, detached state, and explicit compaction status. Cursors,
checkpoints, effects, and materialization internals are not application data.

`compact` is an explicit, idempotent action. It preserves the visible value,
causal history, and mergeability. It is not causal garbage collection. The call
returns after the requested Wasm compaction finishes. Embedded never runs
compaction, removal, a scheduler, or a size threshold automatically.

Embedded never performs causal garbage collection. Retention, revision removal,
detached-state removal, and compaction policy stay in application code.

An app owns when and for whom maintenance runs. Its action authorizes access,
then calls `ctx.runAction(components.embedded.crdt.compact, { table, rowId,
field })`. A client awaits that wrapper with `client.action(api.crdt.compact, {
rowId, field })`. For unattended work, target the app action with
`ctx.scheduler`, a Convex cron, Workpool, or a CLI. The app rechecks its durable
tenant or document policy; Embedded does not create a second maintenance
scheduler.

`remove` targets exactly one epoch. Pass the field's current epoch as
`expectedEpoch` to remove detached state, or an epoch that `rev.restore` has
already superseded to reclaim history the field no longer reads; a superseded
epoch is removable while the field stays active, and the field and its current
epoch survive. The current epoch of an attached field is rejected. Repeat the
same call until it returns `{ isDone: true }`.
It is bounded and idempotent; a completed removal can be repeated safely. A
retained revision can keep the required CRDT state alive, in which case removal
rejects until the app has removed that revision. If the live document is already
gone, authorize the cleanup through a durable app-owned access record rather
than by reading the deleted row.
