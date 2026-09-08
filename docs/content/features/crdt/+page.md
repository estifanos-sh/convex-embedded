---
title: CRDT fields
description: Model simple collaborative text or application-owned collaborative documents, then maintain their history explicitly.
---

# CRDT fields

`e.text()`, `e.count()`, `e.set()`, and `e.doc()` are logical collaborative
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

## Structural collaborative documents

Use `e.doc(...)` when an editor binding needs a real `convex-crdt` `collaborative document`,
for example `loro-prosemirror`. Its validator describes the logical value made
available to application code; it is not durable CRDT projection storage.

The projection must admit every root container the binding creates, because the
materialized projection is validated against it on every write. `loro-prosemirror`
creates the roots `doc` and `data`, so the shape stays an open record rather than
one the schema guesses:

```ts
body: e.doc(v.record(v.string(), v.any()));
```

The application defines both authorization boundaries. The query returns only a
capability for an authorized field, and the mutation authorizes the submitted
update again. The component never grants arbitrary field access.

```ts
import { docField } from "@estifanos-sh/convex-embedded/server";

export const body = replicated.query({
  args: { id: v.id("documents") },
  handler: async (ctx, { id }) => {
    const document = await ctx.db.get("documents", id);
    if (!document) throw new Error("NOT_FOUND");
    await requireCanEdit(ctx, id);
    return docField("documents", id, "body", document.body);
  },
});
```

Provide `client.loro` an app-authored apply mutation that authorizes the same
field and forwards the opaque update to the CRDT writer.

`client.loro` opens that capability as a real application-owned `collaborative document`. The
embedded worker stores and replicates updates; it does not bundle or own the
editor's the CRDT engine runtime.

```ts
import { collaborative document } from "convex-crdt";

const body = await client.doc({
  capability: api.documents.body,
  apply: api.documents.bodyApply,
  args: { id },
  create: () => new collaborative document(),
});

const doc = body.doc;
await body.flush();
```

`create` fixes the handle's document type, so a binding-specific container shape
reaches the binding without a cast at the call site. For `loro-prosemirror`:

```ts
import type { collaborative documentType } from "loro-prosemirror";

const body = await client.doc({
  capability: api.documents.body,
  apply: api.documents.bodyApply,
  args: { id },
  create: (): collaborative documentType => new collaborative document() as collaborative documentType,
});

const editor = EditorState.create({ schema, plugins: [the CRDT engineSyncPlugin({ doc: body.doc })] });
```

`convex-crdt` is a peer dependency of `loro-prosemirror` and Embedded never
constructs a `collaborative document` itself, so the binding and the handle share one the CRDT engine
runtime instance as long as the app resolves a single `convex-crdt` copy.

`flush()` waits until updates observed before the call are durable locally.
Use `onDocument` to rebind an editor if an authoritative rejection replaces the
document identity, and `onStatus` to surface dirty or failed local writes.

## Explicit maintenance

The hosted component exposes three CRDT operations:

- `components.embedded.crdt.get({ table, rowId, field })`
- `components.embedded.crdt.list({ where, paginationOpts })`
- `components.embedded.crdt.remove({ table, rowId, field, expectedEpoch, numItems })`

`get` returns one field or `null`; `list` returns
`{ page, isDone, continueCursor }`. They expose field lifecycle state, including
kind, epoch, detached state, and compaction status. Cursors, checkpoints,
effects, and materialization internals are not application data.

Compaction has no entry point. A push folds the field it is already writing into
a fresh checkpoint once that field's tail has grown enough to pay for the
rewrite, reusing the checkpoint and tail the push already read to verify its own
effect. The fold preserves the visible value, causal history, and mergeability,
and it removes only the checkpoint its own output supersedes. Embedded never
runs removal, a scheduler, or a size threshold automatically.

Embedded never performs causal garbage collection. Retention, revision removal,
and detached-state removal stay in application code.

An app owns when and for whom maintenance runs. Its function authorizes access,
then calls `components.embedded.crdt.remove` or the `rev` operations. For
unattended work, target the app function with `ctx.scheduler`, a Convex cron,
Workpool, or a CLI. The app rechecks its durable tenant or document policy;
Embedded does not create a maintenance scheduler.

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
