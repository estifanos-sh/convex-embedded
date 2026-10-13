---
title: Browser and Vite
description: Build the browser worker, WASM storage engine, and generated local module registry.
---

# Browser and Vite

```ts
import { convexEmbedded } from "@estifanos-sh/convex-embedded/vite";
import { defineConfig } from "vite";

import schema from "./convex/schema";

export default defineConfig({
  plugins: [convexEmbedded({ schema })],
});
```

The adapter discovers device-capable functions, generates
`convex/embedded.generated.ts` and `convex/embeddedSearch.ts` (the internal
mutation that keeps a searched collaborative text's copy in its row), builds the
dedicated worker, and emits the WASM storage asset. One worker owns one storage instance; the page client sends
function calls to it.

```ts
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

const client = new ConvexEmbeddedClient({ url: import.meta.env.VITE_CONVEX_URL });
await client.open();
```

Pass `local` to the adapter when the application has device-only function
roots. `convexDir`, `schemaPath`, and `generatedPath` override their conventional
paths.

Production responses must include:

```http
Cross-Origin-Opener-Policy: same-origin
Cross-Origin-Embedder-Policy: require-corp
```

Serve worker and WASM assets from the same origin or with compatible
cross-origin headers. OPFS provides durable browser storage. A browser context
that cannot provide it (no OPFS, an insecure context, blocked site data, a
private window) still opens the client, with its store in memory: its data is
gone on reload, `connection.get().local` reports `durable: false`, and
`client.flush()` resolves at once, with nothing to sync. The
`runtime.open` span and devtools name the check that failed and its error.
