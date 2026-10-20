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
`convex/embedded.generated.ts`, `convex/embeddedTransport/` (for each module of
replicated functions, the internal queries the deployment runs their pages
through and the internal mutations it runs devices' writes and nested calls
through, so each function registers exactly the arguments and return value it
declares) and, when a search index names a collaborative
text, `convex/embeddedSearch.ts` (the internal mutation that keeps its copy in
its row), builds the
dedicated worker, and emits the WASM storage asset. One worker owns one storage instance; the page client sends
function calls to it.

```ts
import { ConvexEmbeddedClient } from "@estifanos-sh/convex-embedded/browser";

const client = new ConvexEmbeddedClient({ url: import.meta.env.VITE_CONVEX_URL });
await client.open();
```

Pass `local` to the adapter when the application has device-only function
roots. `convexDir`, `schemaPath`, and `generatedPath` override their conventional
paths. `generatedPath` is relative to `convexDir` and is checked in beside the
schema; the adapter refuses a path inside `_generated/`, which Convex's code
generator empties of every file it did not write.

The store runs in one dedicated worker, on its one thread, so the page needs no
cross-origin isolation headers. Serve worker and WASM assets from the same
origin. The build also writes the device pack's files, named by their content:
the `.sec` sections, ICU's data (`icu-*.dat`, about 11 MB) and the `.manifest`.
A device downloads each once, on its first open, into OPFS. Serve them with a
compressed `Content-Encoding` (brotli shrinks ICU's data about threefold) and
`Cache-Control: public, max-age=31536000, immutable`. The browser decodes the
body before the device verifies it, so nothing about the digest or size
changes. OPFS provides durable browser storage. A browser context
that cannot provide it (no OPFS, an insecure context, blocked site data, a
private window) still opens the client, with its store in memory: its data is
gone on reload, and `client.flush()` resolves at once, with nothing to sync.
The `runtime.open` span (`durable: false`) and devtools name the check that
failed and its error.
