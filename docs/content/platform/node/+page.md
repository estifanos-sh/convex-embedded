---
title: Node and Bun
description: Run Embedded on a worker thread with the packaged native storage addon.
---

# Node and Bun

Node and Bun run the store, the device-capable Convex functions and replication on a
`worker_threads` Worker the client starts, over the packaged Rust-native addon. Your program's
main thread only posts calls to it and receives their answers, as a browser page does with its
worker, so it never waits on the store.

The worker loads the application from `convex/embedded.generated.ts`, the contract the bundler
writes: its schema, its Convex modules, its device-only modules and its module graph hash. A
bundler adapter writes it as it builds (`@estifanos-sh/convex-embedded/unplugin` for esbuild,
Rollup, Rolldown, Rspack or webpack, or the Vite adapter); commit it, and never edit it by hand.

```ts
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/node";

const client = new ConvexEmbeddedClient({
  application: new URL("./convex/embedded.generated.js", import.meta.url),
  path: ".convex-embedded/app.store",
  url: process.env.CONVEX_URL,
});

await client.open();
```

`application` is the generated module as your program runs it: a `file:` URL, or a path resolved
from the working directory. Both threads import it at run time, and with it the modules it names,
from where they sit beside it, so run the sources as they are laid out: Bun runs them directly,
and Node runs what a TypeScript build that keeps the layout emits. `path` is the store's file,
`url` the optional Convex deployment, and `otel` your `@opentelemetry/api` module.

Use `@estifanos-sh/convex-embedded/bun` for Bun; it takes the same options. `close()` closes the
store and ends its worker. A worker that fails fails the client with `EMBEDDED_RUNTIME`, and
every call it held settles at once.

The package carries its native addons inside itself, under `dist/native/<target>`, and the worker
loads the one for the current operating system and architecture: macOS on Apple silicon (Intel
Macs are not supported), Linux x64 and arm64 (glibc), and Windows x64. There are no per-platform
packages. Set `CONVEX_EMBEDDED_NATIVE` to an absolute `.node` path to use a source-built artifact.
`CONVEX_EMBEDDED_NATIVE_TRACE=1` prints resolution diagnostics.

Node and Bun do not use the browser's WASM artifact, Metro, or cross-origin isolation.
