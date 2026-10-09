---
title: Node and Bun
description: Run Embedded with the packaged native storage addon.
---

# Node and Bun

Node and Bun execute device-capable Convex functions in the current JavaScript
process and store data through the packaged Rust-native addon.

```ts
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/node";
import schema from "./convex/schema.js";

const client = new ConvexEmbeddedClient({
  modules: {
    documents: () => import("./convex/documents.js"),
    embedded: () => import("./convex/embedded.js"),
  },
  path: ".convex-embedded/app.store",
  schema,
  url: process.env.CONVEX_URL,
});

await client.open();
```

Use `@estifanos-sh/convex-embedded/bun` for Bun. Both clients accept `schema`,
`modules`, a writable `path`, optional local module loaders, and an optional
Convex `url`. A Bun program built with `bun build --compile` also passes
`native` from `@estifanos-sh/convex-embedded/bun/native`, so the binary embeds
the addon.

The package carries its native addons inside itself, under
`dist/native/<target>`, and loads the one for the current operating system and
architecture: macOS on Apple silicon (Intel Macs are not supported), Linux x64
and arm64 (glibc), and Windows x64. There are no per-platform packages. Set `CONVEX_EMBEDDED_NATIVE` to an absolute `.node` path to use a
source-built artifact. `CONVEX_EMBEDDED_NATIVE_TRACE=1` prints resolution
diagnostics.

Node and Bun do not use the browser worker, WASM artifact, Metro, or
cross-origin isolation.
