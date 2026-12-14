---
title: Files
description: Convex file storage on the device, offline included, and how files move between devices and the deployment.
---

Convex's file storage works on the device, offline included: `ctx.storage.generateUploadUrl`,
`getUrl`, `delete` and `getMetadata` in replicated functions, `ctx.storage.store` and `get` in a
mutation (convex 1.48) and in a local action, and `ctx.db.system.get` and `ctx.db.system.query`
on `_storage` and `_scheduled_functions`. A file stored offline has its `Id<"_storage">` at once and uploads when the
device reconnects, before any write that names it reaches the deployment. A page uploads through
`UploadFetch`, a `fetch` that fulfills a device-local upload URL and forwards every other request,
or stores the bytes in a device-only action, as the demo places an image in a page:

<!-- sample: demos/notes/local/attachments.ts -->

```ts
/** Stores the bytes on this device, checked against what was chosen. */
async function store(
  ctx: {
    storage: {
      store(blob: Blob): Promise<Id<"_storage">>;
      get(id: Id<"_storage">): Promise<Blob | null>;
    };
  },
  bytes: ArrayBuffer,
  contentType: string,
) {
  const storageId = await ctx.storage.store(new Blob([bytes], { type: contentType }));
  const stored = await ctx.storage.get(storageId);
  if (stored === null || stored.size !== bytes.byteLength) {
    throw new Error("The stored file does not match the chosen one.");
  }
  return { storageId, size: stored.size };
}

/**
 * Stores an image (or any file) on this device and places it as a block of a shared page
 * (`blocks:image`), online or offline: the device uploads the file before the block's replay
 * reaches the deployment. A private page's file is posted to `files:generateUploadUrl`'s URL and
 * named by `blocks:image`, which seals it: a file stored here stays plain
 * (docs/spec/fields/sealed.yaml, File).
 */
export const image = local.action({
  args: {
    bytes: v.bytes(),
    contentType: v.string(),
    space: v.id("spaces"),
    page: v.id("pages"),
    token: v.string(),
    parent: v.union(v.id("blocks"), v.null()),
    after: v.union(v.id("blocks"), v.null()),
    props: v.record(v.string(), v.any()),
  },
  returns: v.string(),
  handler: async (ctx, { bytes, contentType, props, ...block }) => {
    const { storageId } = await store(ctx, bytes, contentType);
    const type = contentType.startsWith("image/") ? "image" : "file";
    const id = await ctx.runMutation(api.blocks.image, { ...block, file: storageId, type, props });
    if (typeof id !== "string") throw new Error("The image block was not placed.");
    return id;
  },
});
```

`getUrl` answers a device-local URL while the device holds the bytes.

A replicated mutation's `ctx.storage.store` stores its file with the mutation: a mutation that
throws stores nothing, and its file reads back in the same run without counting as a file read.
Offline, the file uploads when the device reconnects, before the mutation's replay, and the
replay's `store` answers the file the device uploaded, so the deployment keeps one copy. Reads
and stores count toward Convex's file limits (`filesRead`, `fileReadBytes`, `filesWritten`,
`fileWriteBytes`) on the device as on the deployment.

A file created on the deployment or on another device reaches the device through the rows that
name it: when a held page's rows name it, the device downloads it, checks its size and sha256, and
installs it under the id the row names. Online, a query reading it loads (`undefined`) until it
lands; offline, a read of it before its bytes arrive is refused `EMBEDDED_UNHELD`, never
answered `null`. It leaves the device once no held page names it,
and a delete on the deployment takes it off every device.

A file named by a [sealed field](/features/sealed-fields#sealed-files)
(`e.sealed(v.id("_storage"), audience)`) is sealed on the device before it uploads, so the
deployment stores only its envelope; `getUrl` on a member's device serves the opened bytes.

The sha256 is encoded as the deployment encodes it: base64 in a `_storage` document, hex from
`ctx.storage.getMetadata`, and base64 in `ctx.storage.store(blob, { sha256 })`, which refuses a
blob whose digest differs.

## Further reading

- Convex's [file storage](https://docs.convex.dev/file-storage), the API this page keeps.
- [Guarantees](/features/guarantees#rows-outbox-identity-and-journal), how a stored file survives a
  crash and how an upload is verified.
