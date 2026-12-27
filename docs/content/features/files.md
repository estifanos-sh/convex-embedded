---
title: Files
description: Convex file storage on the device, offline included, and how files move between devices and the deployment.
---

Convex's file storage works on the device, offline included: `ctx.storage.generateUploadUrl`,
`getUrl`, `delete` and `getMetadata` in replicated functions, `ctx.storage.store` and `get` in a
mutation (convex 1.48) and in a local action, and `ctx.db.system.get` and `ctx.db.system.query`
on `_storage` and `_scheduled_functions`. A file stored offline has its `Id<"_storage">` at once and, unless it is
[local](#local-files), uploads when the device reconnects, before any write that names it reaches the deployment. A page uploads through
`UploadFetch`, a `fetch` that fulfills a device-local upload URL and forwards every other request,
as the demo places an image in a page, one path for a shared and a private space alike:

<!-- sample: demos/notes/lib/blocks.ts -->

```ts
  async attach<B>(
    post: Post<B>,
    body: B,
    place: Place,
    file: Omit<Attached, "storage">,
  ): Promise<BlockId> {
    const answer = await post(await this.uploadUrl(), {
      method: "POST",
      headers: { "Content-Type": file.contentType },
      body,
    });
    const storage = answer.ok ? decodeUploaded(await answer.json()) : undefined;
    if (storage === undefined) throw new ConvexError({ code: "NOT_UPLOADED", name: file.name });
    return this.image(place, file.token, { ...file, storage });
  }
```

`getUrl` answers a device-local URL while the device holds the bytes.

A replicated mutation's `ctx.storage.store` stores its file with the mutation: a mutation that
throws stores nothing, and its file reads back in the same run without counting as a file read.
Offline, the file uploads when the device reconnects, before the mutation's replay, and the
replay's `store` answers the file the device uploaded, so the deployment keeps one copy. Reads
and stores count toward Convex's file limits (`filesRead`, `fileReadBytes`, `filesWritten`,
`fileWriteBytes`) on the device as on the deployment.

A file created on the deployment or on another device reaches the device through a query that asks
for its URL and returns it: the device downloads it, checks its size and sha256, and installs it
under the file's id. Online, a query reading it loads (`undefined`) until it lands; offline, a read
of it before its bytes arrive is refused `EMBEDDED_UNHELD`, never answered `null`. It leaves the
device once no held query's answer serves it, so a delete on the deployment reaches a device as
those queries answer again. No answer says a file is gone, so a query that reads a deleted file
shows the deployment's result and does not run on the device.

A file named by a [sealed field](./sealed-fields.md#sealed-files)
(`e.sealed(v.id("_storage"), audience)`) is sealed on the device before it uploads, so the
deployment stores only its envelope; `getUrl` on a member's device serves the opened bytes.

The sha256 is encoded as the deployment encodes it: base64 in a `_storage` document, hex from
`ctx.storage.getMetadata`, and base64 in `ctx.storage.store(blob, { sha256 })`, which refuses a
blob whose digest differs.

## Local files

A file a `local.*` function stores, or one posted to a URL its `generateUploadUrl` answered, stays
on the device, as a local table's rows do, and never uploads. A replicated function cannot reach it:
a call that names its id is refused `EMBEDDED_UNSUPPORTED`, and `system.query("_storage")` leaves it
out. To share one, a local function passes its bytes to a replicated mutation, which stores them. A
local function reads replicated files too, but deletes only local ones.

## Further reading

- Convex's [file storage](https://docs.convex.dev/file-storage), the API this page keeps.
- [Guarantees](./guarantees.md#rows-outbox-identity-and-journal), how a stored file survives a
  crash and how an upload is verified.
