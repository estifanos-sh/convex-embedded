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
as the demo places an image in a page, one path for a shared and a private space alike:

<!-- sample: demos/notes/web/src/lib/writes.ts -->

```ts
  async store(stored: Stored): Promise<string> {
    const { file, token } = stored;
    const contentType = file.type || "application/octet-stream";
    const props = {
      backgroundColor: "default",
      caption: "",
      height: stored.height,
      name: file.name,
      previewWidth: stored.width,
      showPreview: true,
      textAlignment: "left",
      url: `${filePath}${encodeURIComponent(token)}`,
      width: stored.width,
    };
    const place = { space: this.space, page: this.page, token, ...stored.place };
    const url = await this.client.mutation(api.files.generateUploadUrl, {});
    const answer = await fetch(url, {
      method: "POST",
      headers: { "Content-Type": contentType },
      body: file,
    });
    const storage = decodeUploaded(await answer.json());
    if (storage === undefined) throw new ConvexError({ code: "NOT_UPLOADED", name: file.name });
    return await this.client.mutation(api.blocks.image, {
      ...place,
      file: storage,
      type: contentType.startsWith("image/") ? "image" : "file",
      props,
    });
  }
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
